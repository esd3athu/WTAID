//! Recording session: poll the game and append every frame to a JSONL file.

use std::fmt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use wtaid_telemetry::http::{DEFAULT_BASE_URL, DEFAULT_TIMEOUT, HttpSource};
use wtaid_telemetry::{Event, JsonlRecorder, PollConfig, Poller, SourceKind};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Where to write the JSONL recording.
    #[arg(long, short, default_value = "flight.jsonl")]
    out: PathBuf,

    /// Base URL of the local game server.
    #[arg(long, default_value = DEFAULT_BASE_URL)]
    url: String,

    /// Polling rate in Hz.
    #[arg(long, default_value_t = 20.0)]
    rate: f64,

    /// Stop after this many seconds. 0 records until interrupted.
    #[arg(long, default_value_t = 0.0)]
    duration: f64,

    /// Request timeout in milliseconds.
    #[arg(long, default_value_t = DEFAULT_TIMEOUT.as_millis() as u64)]
    timeout_ms: u64,

    /// Record `/indicators` only, without pairing it with `/state`.
    #[arg(long)]
    no_state: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Frames arrive and report `valid: true`.
    InFlight,
    /// The server answers but there is no aircraft (hangar, loading, tank).
    Waiting,
    /// The server does not answer at all.
    Unreachable,
}

impl fmt::Display for Link {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::InFlight => "in-flight",
            Self::Waiting => "waiting-for-battle",
            Self::Unreachable => "unreachable",
        };
        formatter.write_str(text)
    }
}

#[derive(Debug, Default)]
struct Session {
    frames: u64,
    inflight: u64,
    state_frames: u64,
    errors: u64,
    parse_errors: u64,
    link: Option<Link>,
}

impl Session {
    fn status(&self, elapsed: Duration, bytes: u64) -> String {
        let seconds = elapsed.as_secs_f64().max(f64::MIN_POSITIVE);
        let rate = self.frames as f64 / seconds;
        let link = self
            .link
            .map_or_else(|| "starting".to_string(), |link| link.to_string());
        format!(
            "[{:>6.1}s] frames {} | inflight {} | state {} | {:.1} MB | {:.1} Hz | link {} | errors {} | parse-errors {}",
            elapsed.as_secs_f64(),
            self.frames,
            self.inflight,
            self.state_frames,
            bytes as f64 / (1024.0 * 1024.0),
            rate,
            link,
            self.errors,
            self.parse_errors,
        )
    }
}

pub fn run(args: &Args) -> Result<()> {
    if args.rate <= 0.0 {
        anyhow::bail!("--rate must be greater than zero");
    }

    let source = if args.no_state {
        HttpSource::new(&args.url, Duration::from_millis(args.timeout_ms))
    } else {
        HttpSource::with_state(&args.url, Duration::from_millis(args.timeout_ms))
    };
    let endpoint = source.url().to_string();
    let state_endpoint = source.state_url().map(ToString::to_string);

    let mut recorder = JsonlRecorder::create_with_state(
        &args.out,
        SourceKind::Http,
        &endpoint,
        state_endpoint.as_deref(),
    )
    .with_context(|| format!("cannot create the recording {}", args.out.display()))?;

    let mut poller = Poller::spawn(source, PollConfig::from_rate_hz(args.rate));

    eprintln!("recording {endpoint} -> {}", args.out.display());
    if let Some(state_endpoint) = &state_endpoint {
        eprintln!("pairing   {state_endpoint}");
    }
    eprintln!("press Ctrl+C to stop");
    eprintln!();

    let started = Instant::now();
    let mut status_at = Instant::now();
    let mut session = Session::default();
    let mut interrupted = false;

    while let Some(event) = poller.recv() {
        match event {
            Event::Snapshot(snapshot) => {
                let link = match snapshot.indicators() {
                    Ok(indicators) if indicators.valid() => Link::InFlight,
                    Ok(_) => Link::Waiting,
                    Err(_) => {
                        session.parse_errors += 1;
                        Link::Waiting
                    }
                };
                if link == Link::InFlight {
                    session.inflight += 1;
                }
                if snapshot.has_state() {
                    session.state_frames += 1;
                }
                session.link = Some(link);

                recorder
                    .write_frame(&snapshot)
                    .context("cannot write to the recording")?;
                session.frames += 1;
            }
            Event::Error { .. } => {
                session.errors += 1;
                session.link = Some(Link::Unreachable);
            }
            Event::Exhausted => break,
        }

        if status_at.elapsed() >= Duration::from_secs(1) {
            eprintln!("{}", session.status(started.elapsed(), recorder.bytes()));
            status_at = Instant::now();
        }

        if args.duration > 0.0 && started.elapsed().as_secs_f64() >= args.duration {
            interrupted = true;
            break;
        }
    }

    let stats = poller.stop();

    eprintln!();
    eprintln!(
        "wrote {} frames ({} with state, {:.1} MB) in {:.1}s to {}",
        recorder.frames(),
        recorder.state_frames(),
        (recorder.bytes() + recorder.state_bytes()) as f64 / (1024.0 * 1024.0),
        started.elapsed().as_secs_f64(),
        recorder.path().display(),
    );

    if let Some(stats) = stats {
        if stats.errors > 0 {
            eprintln!("{} poll(s) failed, see docs/telemetry.md", stats.errors);
        }
    }

    if session.frames == 0 {
        anyhow::bail!("nothing was recorded, is War Thunder running?");
    }

    if state_endpoint.is_some() && session.state_frames == 0 {
        eprintln!(
            "warning: /state returned nothing; the recording only has instruments\n\
             the HUD will fall back to derived airspeed and load factor"
        );
    }

    // A recording full of `valid: false` looks like success but is useless: it
    // happens when the tool is started in the hangar, in a tank or in spectator
    // mode. Fail loudly instead of shipping an empty file.
    if session.inflight == 0 {
        anyhow::bail!(
            "captured {} frame(s) but none were in an aircraft\n\
             the file is still on disk: {}\n\
             get into a battle or a test flight, take off, then record again",
            session.frames,
            recorder.path().display()
        );
    }

    if !interrupted && session.parse_errors > 0 {
        eprintln!(
            "warning: {} frame(s) did not parse, the recording is still usable",
            session.parse_errors
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_reports_rate_and_link() {
        let session = Session {
            frames: 120,
            inflight: 118,
            state_frames: 120,
            errors: 1,
            parse_errors: 0,
            link: Some(Link::InFlight),
        };
        let line = session.status(Duration::from_secs(6), 2 * 1024 * 1024);
        assert!(line.contains("120"));
        assert!(line.contains("inflight 118"));
        assert!(line.contains("state 120"));
        assert!(line.contains("20.0 Hz"));
        assert!(line.contains("in-flight"));
        assert!(line.contains("2.0 MB"));
    }
}
