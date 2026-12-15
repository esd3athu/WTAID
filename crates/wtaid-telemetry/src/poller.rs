//! The polling loop that drives a [`TelemetrySource`].
//!
//! Polling runs on its own thread and reports through an `mpsc` channel, so a
//! renderer never blocks on a slow HTTP response. Errors back off exponentially:
//! a closed game answers `connection refused` immediately, and without a backoff
//! a 20 Hz loop would spin the CPU for nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use crate::source::{Poll, RawSnapshot, TelemetrySource};

/// How often to poll, and how patient to be when the game is not answering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollConfig {
    /// Delay between successful polls.
    pub interval: Duration,
    /// Upper bound for the exponential retry delay after a failure.
    pub max_backoff: Duration,
}

impl Default for PollConfig {
    fn default() -> Self {
        Self {
            interval: Duration::from_millis(50),
            max_backoff: Duration::from_secs(1),
        }
    }
}

impl PollConfig {
    /// Build a config from a polling rate in Hz, clamped to `0.1..=120`.
    #[must_use]
    pub fn from_rate_hz(hz: f64) -> Self {
        let hz = hz.clamp(0.1, 120.0);
        Self {
            interval: Duration::from_secs_f64(1.0 / hz),
            ..Self::default()
        }
    }
}

/// What the poller reports to its consumer.
#[derive(Debug, Clone)]
pub enum Event {
    /// A fresh, unparsed frame.
    Snapshot(RawSnapshot),
    /// The source failed; the poller will retry after `retry_in`.
    Error {
        /// Human readable cause.
        message: String,
        /// Delay before the next attempt.
        retry_in: Duration,
    },
    /// The source has no more frames (only ever sent by replay).
    Exhausted,
}

/// Counters returned when the poller is stopped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PollStats {
    /// Frames delivered.
    pub frames: u64,
    /// Failed polls.
    pub errors: u64,
    /// Wall clock time from start to stop.
    pub elapsed: Duration,
    /// `true` if the loop was told to stop rather than finishing the source.
    pub stopped: bool,
}

/// Background polling thread plus the channel it feeds.
#[derive(Debug)]
pub struct Poller {
    stop: Arc<AtomicBool>,
    receiver: Receiver<Event>,
    handle: Option<JoinHandle<PollStats>>,
    thread: Option<Thread>,
}

impl Poller {
    /// Start polling `source` on a dedicated thread.
    ///
    /// # Panics
    ///
    /// Panics if the OS refuses to spawn a thread, which only happens when the
    /// process is already out of resources.
    #[must_use]
    pub fn spawn<S>(mut source: S, config: PollConfig) -> Self
    where
        S: TelemetrySource + 'static,
    {
        // Bounded: if the consumer stalls (for example while a window is
        // being dragged), the poller waits instead of growing an unbounded
        // queue of stale telemetry bodies in memory.
        let (sender, receiver) = mpsc::sync_channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("wtaid-poller".to_string())
            .spawn(move || run(&mut source, config, &sender, &thread_stop))
            .expect("failed to spawn the telemetry poller thread");
        let thread = handle.thread().clone();

        Self {
            stop,
            receiver,
            handle: Some(handle),
            thread: Some(thread),
        }
    }

    /// The receiving end of the event channel.
    #[must_use]
    pub fn events(&self) -> &Receiver<Event> {
        &self.receiver
    }

    /// Block until the next event, or `None` if the poller thread is gone.
    #[must_use]
    pub fn recv(&self) -> Option<Event> {
        self.receiver.recv().ok()
    }

    /// Ask the thread to stop and wait for it. Safe to call more than once.
    pub fn stop(&mut self) -> Option<PollStats> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.unpark();
        }
        self.handle.take().and_then(|handle| handle.join().ok())
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                thread.unpark();
            }
            let _ = handle.join();
        }
    }
}

fn run<S: TelemetrySource>(
    source: &mut S,
    config: PollConfig,
    sender: &SyncSender<Event>,
    stop: &AtomicBool,
) -> PollStats {
    let started = Instant::now();
    let mut stats = PollStats::default();
    let mut backoff = config.interval;

    loop {
        if stop.load(Ordering::Relaxed) {
            stats.stopped = true;
            break;
        }

        let tick = Instant::now();
        match source.poll() {
            Ok(Poll::Data(snapshot)) => {
                backoff = config.interval;
                stats.frames += 1;
                if sender.send(Event::Snapshot(snapshot)).is_err() {
                    break;
                }
                wait_until(tick + config.interval, stop);
            }
            Ok(Poll::Exhausted) => {
                let _ = sender.send(Event::Exhausted);
                break;
            }
            Err(error) => {
                stats.errors += 1;
                let retry_in = backoff;
                let delivered = sender
                    .send(Event::Error {
                        message: error.to_string(),
                        retry_in,
                    })
                    .is_ok();
                if !delivered {
                    break;
                }
                wait_until(tick + retry_in, stop);
                backoff = (backoff * 2).min(config.max_backoff);
            }
        }
    }

    stats.elapsed = started.elapsed();
    stats
}

/// Sleep until `deadline`, waking early if `stop` is raised and the poller is
/// unparked by [`Poller::stop`]. No periodic wakeups between polls.
fn wait_until(deadline: Instant, stop: &AtomicBool) {
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        thread::park_timeout(deadline - now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::TelemetryError;
    use crate::source::SourceKind;

    struct Fixed {
        remaining: usize,
        seq: u64,
    }

    impl TelemetrySource for Fixed {
        fn kind(&self) -> SourceKind {
            SourceKind::Replay
        }

        fn poll(&mut self) -> Result<Poll, TelemetryError> {
            if self.remaining == 0 {
                return Ok(Poll::Exhausted);
            }
            self.remaining -= 1;
            self.seq += 1;
            Ok(Poll::Data(RawSnapshot::new(
                self.seq,
                "fixed",
                format!(r#"{{"valid":true,"n":{}}}"#, self.seq),
            )))
        }
    }

    struct Failing;

    impl TelemetrySource for Failing {
        fn kind(&self) -> SourceKind {
            SourceKind::Http
        }

        fn poll(&mut self) -> Result<Poll, TelemetryError> {
            Err(TelemetryError::Http("connection refused".to_string()))
        }
    }

    fn drain(poller: &Poller) -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(event) = poller.recv() {
            events.push(event);
            if matches!(events.last(), Some(Event::Exhausted)) {
                break;
            }
        }
        events
    }

    #[test]
    fn delivers_every_frame_then_reports_exhaustion() {
        let config = PollConfig {
            interval: Duration::from_millis(1),
            ..PollConfig::default()
        };
        let poller = Poller::spawn(
            Fixed {
                remaining: 3,
                seq: 0,
            },
            config,
        );
        let events = drain(&poller);

        let frames: Vec<u64> = events
            .iter()
            .filter_map(|event| match event {
                Event::Snapshot(snapshot) => Some(snapshot.seq),
                _ => None,
            })
            .collect();

        assert_eq!(frames, vec![1, 2, 3]);
        assert!(matches!(events.last(), Some(Event::Exhausted)));
    }

    #[test]
    fn reports_errors_and_backs_off() {
        let config = PollConfig {
            interval: Duration::from_millis(1),
            max_backoff: Duration::from_millis(4),
        };
        let mut poller = Poller::spawn(Failing, config);

        let first = poller.recv().expect("first error");
        match first {
            Event::Error { message, retry_in } => {
                assert!(message.contains("connection refused"));
                assert_eq!(retry_in, Duration::from_millis(1));
            }
            other => panic!("expected an error event, got {other:?}"),
        }

        let second = poller.recv().expect("second error");
        match second {
            Event::Error { retry_in, .. } => assert!(retry_in >= Duration::from_millis(1)),
            other => panic!("expected an error event, got {other:?}"),
        }

        let stats = poller.stop().unwrap();
        assert!(stats.errors >= 2);
        assert!(stats.stopped);
    }

    #[test]
    fn stops_promptly_while_idle() {
        let config = PollConfig {
            interval: Duration::from_millis(5),
            ..PollConfig::default()
        };
        let mut poller = Poller::spawn(
            Fixed {
                remaining: 1000,
                seq: 0,
            },
            config,
        );
        std::thread::sleep(Duration::from_millis(20));
        let stats = poller.stop().unwrap();
        assert!(stats.stopped);
        assert!(stats.elapsed < Duration::from_secs(1));
    }

    #[test]
    fn rate_is_clamped_to_a_sane_range() {
        assert_eq!(
            PollConfig::from_rate_hz(20.0).interval,
            Duration::from_millis(50)
        );
        assert_eq!(
            PollConfig::from_rate_hz(0.0).interval,
            Duration::from_secs(10)
        );
        assert_eq!(
            PollConfig::from_rate_hz(1000.0).interval,
            Duration::from_secs_f64(1.0 / 120.0)
        );
    }
}
