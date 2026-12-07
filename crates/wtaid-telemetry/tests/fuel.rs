//! Fuel flow and endurance on real frames.

use std::path::PathBuf;

use wtaid_telemetry::{FuelMonitor, Poll, RawSnapshot, ReplaySource, TelemetrySource};

fn snapshots(fixture: &str) -> Vec<RawSnapshot> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(fixture);
    let mut source = ReplaySource::open(path)
        .expect("fixture is missing")
        .instant();
    let mut frames = Vec::new();
    while let Poll::Data(snapshot) = source.poll().expect("fixture is broken") {
        frames.push(snapshot);
    }
    assert!(!frames.is_empty(), "fixture {fixture} has no frames");
    frames
}

#[test]
fn reported_flow_is_used_when_the_gauge_is_frozen() {
    // The game was paused while this was recorded: `fuel` never changes, so the
    // gauge knows nothing yet, but `fuel_consume` is a real 367.51 kg/min.
    let frames = snapshots("pair_f16.jsonl");
    let mut monitor = FuelMonitor::new();
    let mut status = None;
    for snapshot in &frames {
        status = Some(monitor.update(snapshot.fetched_at_ms, &snapshot.readout()));
    }
    let status = status.expect("frames");

    let flow = status.flow_kg_min.expect("reported flow");
    assert!((flow - 367.51).abs() < 0.01, "flow {flow} kg/min");
    let endurance = status.endurance_min.expect("flow is positive");
    assert!(
        (endurance - 1752.266 / flow).abs() < 0.01,
        "endurance {endurance} min"
    );
}

#[test]
fn a_frozen_gauge_measures_zero_flow() {
    // Same recording with the reported value removed: the fallback must see a
    // flat fuel curve and report zero, not invent a burn.
    let frames = snapshots("pair_f16.jsonl");
    let mut monitor = FuelMonitor::with_window(800, 400);
    let mut status = None;
    for snapshot in &frames {
        let mut frame = snapshot.readout();
        frame.fuel_flow_kg_min = None;
        status = Some(monitor.update(snapshot.fetched_at_ms, &frame));
    }
    let status = status.expect("frames");

    assert_eq!(status.flow_kg_min, Some(0.0));
    assert_eq!(status.endurance_min, None);
}
