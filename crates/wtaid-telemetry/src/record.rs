//! Compact JSONL recording of raw telemetry frames.
//!
//! One line per record, no trailing commas, so a recording can be replayed,
//! truncated or `tail -f`'d while it is being written:
//!
//! ```text
//! {"kind":"header","schema":2,"app":"wtaid/0.1.0","source":"http","endpoint":"...","state_endpoint":"...","started_at_ms":1767...}
//! {"kind":"frame","schema":2,"seq":1,"t_ms":1767...,"body":"{\"valid\":true,...}","state":"{\"valid\":true,...}"}
//! ```
//!
//! Schema 2 added the optional `state` body. A frame recorded by schema 1 (or
//! by a build without `/state`) simply has no `state` key and still replays.
//!
//! Every frame is flushed immediately. At 20 Hz that is 20 small writes per
//! second, which is irrelevant next to the cost of the HTTP poll it just did,
//! and it means a crash or Ctrl+C loses at most the frame in flight.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::TelemetryError;
use crate::source::{RawSnapshot, SourceKind, now_ms};

/// Version of the on-disk format. Bump on incompatible changes.
///
/// Schema 2 adds the optional `/state` body to every frame. Schema 1 recordings
/// still load: the missing field defaults to `None`.
pub const RECORDING_SCHEMA: u32 = 2;

const KIND_HEADER: &str = "header";
const KIND_FRAME: &str = "frame";

/// First line of a recording.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeaderRecord {
    /// Format version.
    pub schema: u32,
    /// Always `header`.
    pub kind: String,
    /// Producing build, for example `wtaid/0.1.0`.
    pub app: String,
    /// Source kind, see [`SourceKind::as_str`].
    pub source: String,
    /// Endpoint the frames came from.
    pub endpoint: String,
    /// Paired state endpoint, when the recording has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_endpoint: Option<String>,
    /// Recording start, Unix milliseconds.
    pub started_at_ms: u64,
}

/// One captured frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameRecord {
    /// Format version.
    pub schema: u32,
    /// Always `frame`.
    pub kind: String,
    /// Sequence number within the source.
    pub seq: u64,
    /// Receipt time, Unix milliseconds.
    pub t_ms: u64,
    /// Unmodified `/indicators` response body.
    pub body: String,
    /// Unmodified `/state` response body, when the game served one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

/// Appends frames to a JSONL recording.
#[derive(Debug)]
pub struct JsonlRecorder {
    out: BufWriter<File>,
    path: PathBuf,
    frames: u64,
    state_frames: u64,
    bytes: u64,
    state_bytes: u64,
}

impl JsonlRecorder {
    /// Create (or truncate) a recording file and write its header.
    ///
    /// # Errors
    ///
    /// Returns [`TelemetryError::Io`] if the file cannot be created, or
    /// [`TelemetryError::Json`] if the header cannot be serialised.
    pub fn create(
        path: impl AsRef<Path>,
        source: SourceKind,
        endpoint: &str,
    ) -> Result<Self, TelemetryError> {
        Self::create_with_state(path, source, endpoint, None)
    }

    /// Create a recording that also carries a paired `/state` endpoint.
    ///
    /// # Errors
    ///
    /// See [`JsonlRecorder::create`].
    pub fn create_with_state(
        path: impl AsRef<Path>,
        source: SourceKind,
        endpoint: &str,
        state_endpoint: Option<&str>,
    ) -> Result<Self, TelemetryError> {
        let path = path.as_ref().to_path_buf();

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let file = File::create(&path)?;
        let mut recorder = Self {
            out: BufWriter::new(file),
            path,
            frames: 0,
            state_frames: 0,
            bytes: 0,
            state_bytes: 0,
        };

        let header = HeaderRecord {
            schema: RECORDING_SCHEMA,
            kind: KIND_HEADER.to_string(),
            app: concat!("wtaid/", env!("CARGO_PKG_VERSION")).to_string(),
            source: source.as_str().to_string(),
            endpoint: endpoint.to_string(),
            state_endpoint: state_endpoint.map(ToString::to_string),
            started_at_ms: now_ms(),
        };
        recorder.write_record(&header)?;

        Ok(recorder)
    }

    /// Path the recording is written to.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Frames written so far.
    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Frames that carried a `/state` body.
    #[must_use]
    pub fn state_frames(&self) -> u64 {
        self.state_frames
    }

    /// Total payload bytes recorded so far.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Total `/state` payload bytes recorded so far.
    #[must_use]
    pub fn state_bytes(&self) -> u64 {
        self.state_bytes
    }

    /// Append one frame and flush it to disk.
    ///
    /// # Errors
    ///
    /// Returns [`TelemetryError::Io`] if the write fails (disk full, drive
    /// unplugged) or [`TelemetryError::Json`] if the frame cannot be serialised.
    pub fn write_frame(&mut self, snapshot: &RawSnapshot) -> Result<(), TelemetryError> {
        let record = FrameRecord {
            schema: RECORDING_SCHEMA,
            kind: KIND_FRAME.to_string(),
            seq: snapshot.seq,
            t_ms: snapshot.fetched_at_ms,
            body: snapshot.body.clone(),
            state: snapshot.state.clone(),
        };
        self.write_record(&record)?;

        self.frames += 1;
        self.bytes += snapshot.body.len() as u64;
        if let Some(state) = &snapshot.state {
            self.state_frames += 1;
            self.state_bytes += state.len() as u64;
        }
        self.out.flush()?;

        Ok(())
    }

    fn write_record<T: Serialize>(&mut self, record: &T) -> Result<(), TelemetryError> {
        serde_json::to_writer(&mut self.out, record)?;
        self.out.write_all(b"\n")?;
        self.out.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_header_and_frames() {
        let path = std::env::temp_dir().join(format!(
            "wtaid-recorder-{}-{}.jsonl",
            std::process::id(),
            now_ms()
        ));

        let mut recorder = JsonlRecorder::create_with_state(
            &path,
            SourceKind::Http,
            "/indicators",
            Some("/state"),
        )
        .unwrap();
        recorder
            .write_frame(&RawSnapshot::at(
                1,
                1_000,
                "/indicators",
                r#"{"valid":true}"#,
            ))
            .unwrap();
        recorder
            .write_frame(
                &RawSnapshot::at(2, 1_050, "/indicators", r#"{"valid":true}"#)
                    .with_state(r#"{"valid":true,"Ny":1.0}"#),
            )
            .unwrap();
        drop(recorder);

        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);

        let header: HeaderRecord = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(header.schema, RECORDING_SCHEMA);
        assert_eq!(header.kind, KIND_HEADER);
        assert_eq!(header.source, "http");
        assert_eq!(header.state_endpoint.as_deref(), Some("/state"));

        let frame: FrameRecord = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(frame.seq, 1);
        assert_eq!(frame.body, r#"{"valid":true}"#);
        assert_eq!(frame.state, None);

        let frame: FrameRecord = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(frame.state.as_deref(), Some(r#"{"valid":true,"Ny":1.0}"#));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn reads_a_schema_one_frame_without_state() {
        let frame: FrameRecord = serde_json::from_str(
            r#"{"schema":1,"kind":"frame","seq":1,"t_ms":5,"body":"{\"valid\":true}"}"#,
        )
        .unwrap();
        assert_eq!(frame.schema, 1);
        assert_eq!(frame.state, None);
    }
}
