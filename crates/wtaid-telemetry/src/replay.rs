//! Replay of a JSONL recording as a normal [`TelemetrySource`].
//!
//! A recording is loaded into memory up front. Recordings are small (a 10 minute
//! flight at 20 Hz is roughly 30 MB) and this keeps `poll` allocation-free,
//! which matters when the same path is used for live rendering.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::TelemetryError;
use crate::record::{FrameRecord, HeaderRecord, RECORDING_SCHEMA};
use crate::source::{Poll, RawSnapshot, SourceKind, TelemetrySource};

/// A recording played back in real time or as fast as possible.
#[derive(Debug)]
pub struct ReplaySource {
    frames: Vec<FrameRecord>,
    header: Option<HeaderRecord>,
    next: usize,
    speed: Option<f64>,
    start_instant: Instant,
    origin_frame_ms: u64,
}

impl ReplaySource {
    /// Load a recording from disk.
    ///
    /// Blank lines are ignored. A final, partially written line is dropped
    /// rather than reported, so recordings interrupted by a crash or Ctrl+C
    /// still load up to the last complete frame.
    ///
    /// # Errors
    ///
    /// Returns [`TelemetryError::Io`] if the file cannot be read,
    /// [`TelemetryError::Json`] if a line is not JSON, or
    /// [`TelemetryError::Format`] for an unknown record kind.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, TelemetryError> {
        let text = fs::read_to_string(path)?;
        Self::from_jsonl(&text)
    }

    /// Load a recording from an in-memory string.
    ///
    /// # Errors
    ///
    /// See [`ReplaySource::open`].
    pub fn from_jsonl(text: &str) -> Result<Self, TelemetryError> {
        let lines: Vec<(usize, &str)> = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line.trim()))
            .filter(|(_, line)| !line.is_empty())
            .collect();

        let mut frames = Vec::new();
        let mut header = None;

        for (position, (number, line)) in lines.iter().enumerate() {
            let is_last = position + 1 == lines.len();

            let value: Value = match serde_json::from_str(line) {
                Ok(value) => value,
                // A recording that was cut mid-write ends with a partial line.
                Err(_) if is_last => break,
                Err(error) => return Err(TelemetryError::Json(error)),
            };

            match value.get("kind").and_then(Value::as_str) {
                Some("header") => header = Some(serde_json::from_value(value)?),
                Some("frame") => frames.push(serde_json::from_value::<FrameRecord>(value)?),
                Some(other) => {
                    return Err(TelemetryError::Format(format!(
                        "line {number}: unknown record kind {other:?}"
                    )));
                }
                None => {
                    return Err(TelemetryError::Format(format!(
                        "line {number}: record has no \"kind\" field"
                    )));
                }
            }
        }

        for frame in &frames {
            if frame.schema > RECORDING_SCHEMA {
                return Err(TelemetryError::Format(format!(
                    "recording uses schema {}, this build understands up to {RECORDING_SCHEMA}",
                    frame.schema
                )));
            }
        }

        let origin_frame_ms = frames.first().map_or(0, |frame| frame.t_ms);

        Ok(Self {
            frames,
            header,
            next: 0,
            speed: Some(1.0),
            start_instant: Instant::now(),
            origin_frame_ms,
        })
    }

    /// Number of frames in the recording.
    #[must_use]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// `true` if the recording contains no frames.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Recording header, if the file had one.
    #[must_use]
    pub fn header(&self) -> Option<&HeaderRecord> {
        self.header.as_ref()
    }

    /// Play back as fast as the consumer can keep up with (useful in tests).
    #[must_use]
    pub fn instant(mut self) -> Self {
        self.speed = None;
        self
    }

    /// Play back at a time scale: `1.0` is real time, `0.5` is half speed,
    /// `4.0` is four times faster.
    #[must_use]
    pub fn with_speed(mut self, speed: f64) -> Self {
        self.speed = if speed > 0.0 { Some(speed) } else { None };
        self
    }
}

impl TelemetrySource for ReplaySource {
    fn kind(&self) -> SourceKind {
        SourceKind::Replay
    }

    fn poll(&mut self) -> Result<Poll, TelemetryError> {
        let Some(frame) = self.frames.get(self.next) else {
            return Ok(Poll::Exhausted);
        };
        self.next += 1;

        if let Some(speed) = self.speed {
            let offset_ms = frame.t_ms.saturating_sub(self.origin_frame_ms) as f64;
            let target = Duration::from_secs_f64(offset_ms / 1000.0 / speed);
            let elapsed = self.start_instant.elapsed();
            if target > elapsed {
                std::thread::sleep(target - elapsed);
            }
        }

        let mut snapshot = RawSnapshot::at(
            frame.seq,
            frame.t_ms,
            self.header
                .as_ref()
                .map_or("/indicators", |header| header.endpoint.as_str()),
            frame.body.clone(),
        );
        snapshot.state = frame.state.clone();
        Ok(Poll::Data(snapshot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = concat!(
        r#"{"kind":"header","schema":1,"app":"wtaid/0.1.0","source":"http","endpoint":"/indicators","started_at_ms":1000}"#,
        "\n",
        r#"{"kind":"frame","schema":1,"seq":1,"t_ms":1000,"body":"{\"valid\":true}"}"#,
        "\n",
        r#"{"kind":"frame","schema":1,"seq":2,"t_ms":1050,"body":"{\"valid\":false}"}"#,
        "\n",
    );

    #[test]
    fn replays_frames_in_order() {
        let mut source = ReplaySource::from_jsonl(SAMPLE).unwrap().instant();
        assert_eq!(source.len(), 2);
        assert_eq!(source.header().unwrap().endpoint, "/indicators");

        match source.poll().unwrap() {
            Poll::Data(snapshot) => {
                assert_eq!(snapshot.seq, 1);
                assert!(snapshot.indicators().unwrap().valid());
            }
            Poll::Exhausted => panic!("expected first frame"),
        }

        match source.poll().unwrap() {
            Poll::Data(snapshot) => assert_eq!(snapshot.seq, 2),
            Poll::Exhausted => panic!("expected second frame"),
        }

        assert_eq!(source.poll().unwrap(), Poll::Exhausted);
    }

    #[test]
    fn rejects_unknown_record_kinds() {
        let error = ReplaySource::from_jsonl(r#"{"kind":"wat"}"#).unwrap_err();
        assert!(matches!(error, TelemetryError::Format(_)));
    }

    #[test]
    fn rejects_newer_schema() {
        let text = r#"{"kind":"frame","schema":99,"seq":1,"t_ms":1,"body":"{}"}"#;
        let error = ReplaySource::from_jsonl(text).unwrap_err();
        assert!(matches!(error, TelemetryError::Format(_)));
    }

    #[test]
    fn drops_a_truncated_tail() {
        let text = format!("{SAMPLE}\n{{\"kind\":\"frame\",\"schema\":1,\"seq\":3,\"t_m");
        let source = ReplaySource::from_jsonl(&text).unwrap();
        assert_eq!(source.len(), 2);
    }

    #[test]
    fn replays_the_paired_state_body() {
        let text = concat!(
            r#"{"kind":"frame","schema":2,"seq":1,"t_ms":1,"body":"{\"valid\":true}","#,
            r#""state":"{\"valid\":true,\"Ny\":2.0}"}"#,
        );
        let mut source = ReplaySource::from_jsonl(text).unwrap().instant();
        let Poll::Data(snapshot) = source.poll().unwrap() else {
            panic!("expected a frame");
        };

        assert!(snapshot.has_state());
        let state = snapshot.flight_state().unwrap().unwrap();
        assert_eq!(state.load_factor(), Some(2.0));
    }

    #[test]
    fn rejects_broken_lines_in_the_middle() {
        let text = concat!(
            r#"{"kind":"frame","schema":1,"seq":1,"t_ms":1,"body":"{}"}"#,
            "\n",
            "{not json}",
            "\n",
            r#"{"kind":"frame","schema":1,"seq":3,"t_ms":3,"body":"{}"}"#,
        );
        assert!(ReplaySource::from_jsonl(text).is_err());
    }
}
