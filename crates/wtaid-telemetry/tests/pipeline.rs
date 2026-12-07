//! End-to-end checks of the acquire -> record -> replay pipeline.
//!
//! The fixture is synthetic. It encodes the key shapes the parser promises to
//! support, not a real game response: real captures must be added once they
//! exist, and `docs/telemetry.md` tracks which fields are verified.

use std::time::Duration;

use wtaid_telemetry::{
    Event, Indicators, JsonlRecorder, Poll, PollConfig, Poller, RawSnapshot, ReplaySource,
    SourceKind, TelemetryError, TelemetrySource,
};

fn fixture() -> &'static str {
    include_str!("fixtures/indicators_synthetic.json")
}

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "wtaid-it-{}-{}-{name}.jsonl",
        std::process::id(),
        wtaid_telemetry::source::now_ms()
    ))
}

#[test]
fn parses_the_fixture_the_way_the_overlay_will_read_it() {
    let indicators = Indicators::parse(fixture()).unwrap();

    assert!(indicators.valid());
    assert_eq!(indicators.aircraft_type(), Some("a6m2_zero"));
    assert_eq!(indicators.number("aoa"), Some(3.1));
    assert_eq!(indicators.number("vy"), Some(4.2));
    assert_eq!(indicators.field("vy").unwrap().unit.as_deref(), Some("m/s"));
    assert_eq!(
        indicators.field("flaps").unwrap().unit.as_deref(),
        Some("%")
    );
    assert_eq!(indicators.number("fuel_cons"), Some(7.4));
    assert_eq!(indicators.number("head_temp"), None);

    let controls = indicators.vector("aileron,elevator,rudder").unwrap();
    assert_eq!(controls.len(), 3);
    assert!((controls[1] - 0.34).abs() < f64::EPSILON);

    // Nothing the game sends is thrown away.
    assert_eq!(indicators.number("unknown_future_field"), Some(42.0));
    assert!(
        indicators
            .names()
            .any(|name| name == "unknown_future_field")
    );
}

#[test]
fn recording_replays_byte_for_byte() {
    let path = temp_path("roundtrip");
    let bodies = [
        r#"{"valid":true,"speed":100.0}"#,
        r#"{"valid":true,"speed":101.5}"#,
        r#"{"valid":false}"#,
    ];

    let mut recorder =
        JsonlRecorder::create(&path, SourceKind::Http, "http://127.0.0.1:8111/indicators").unwrap();
    for (index, body) in bodies.iter().enumerate() {
        let seq = index as u64 + 1;
        recorder
            .write_frame(&RawSnapshot::at(
                seq,
                1_000 + seq * 50,
                "/indicators",
                *body,
            ))
            .unwrap();
    }
    drop(recorder);

    let mut replay = ReplaySource::open(&path).unwrap().instant();
    assert_eq!(replay.len(), bodies.len());

    for (index, expected) in bodies.iter().enumerate() {
        match replay.poll().unwrap() {
            Poll::Data(snapshot) => {
                assert_eq!(snapshot.body, *expected);
                assert_eq!(snapshot.seq, index as u64 + 1);
            }
            Poll::Exhausted => panic!("recording ended after {index} frame(s)"),
        }
    }
    assert_eq!(replay.poll().unwrap(), Poll::Exhausted);

    let _ = std::fs::remove_file(&path);
}

/// A source that emits a fixed number of frames, standing in for the game.
struct Scripted {
    remaining: usize,
    seq: u64,
}

impl TelemetrySource for Scripted {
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
            "scripted",
            fixture(),
        )))
    }
}

#[test]
fn poller_delivers_frames_to_a_recorder() {
    let path = temp_path("poller");
    let mut recorder = JsonlRecorder::create(&path, SourceKind::Replay, "scripted").unwrap();

    let poller = Poller::spawn(
        Scripted {
            remaining: 5,
            seq: 0,
        },
        PollConfig {
            interval: Duration::from_millis(1),
            ..PollConfig::default()
        },
    );

    let mut delivered = 0_u64;
    while let Some(event) = poller.recv() {
        match event {
            Event::Snapshot(snapshot) => {
                recorder.write_frame(&snapshot).unwrap();
                delivered += 1;
            }
            Event::Exhausted => break,
            Event::Error { message, .. } => panic!("unexpected error: {message}"),
        }
    }

    assert_eq!(delivered, 5);
    assert_eq!(recorder.frames(), 5);
    drop(recorder);

    let replay = ReplaySource::open(&path).unwrap();
    assert_eq!(replay.len(), 5);

    let _ = std::fs::remove_file(&path);
}
