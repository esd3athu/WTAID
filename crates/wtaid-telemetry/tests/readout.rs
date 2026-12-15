//! The HUD projection: which endpoint feeds which indicator, in which units.

use std::path::PathBuf;

use wtaid_telemetry::{
    FlightState, Indicators, Poll, RawSnapshot, Readout, ReplaySource, TelemetrySource,
};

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

fn state_of(snapshot: &RawSnapshot) -> FlightState {
    snapshot
        .flight_state()
        .expect("fixture has /state")
        .expect("state body is broken")
}

fn indicators_of(snapshot: &RawSnapshot) -> Indicators {
    snapshot.indicators().expect("frame is broken")
}

#[test]
fn airspeed_group_comes_from_state() {
    // The low-altitude frames are the ones where the two endpoints disagree, so
    // they prove which one the HUD actually uses: 645 km/h and M 0.55, not the
    // instrument feed's 586 km/h and M 0.49.
    for snapshot in snapshots("low_altitude_f16.jsonl") {
        let readout = snapshot.readout();
        let state = state_of(&snapshot);
        let indicators = indicators_of(&snapshot);

        assert_eq!(readout.ias_kmh(), state.ias_kmh());
        assert_eq!(readout.mach, state.mach());
        assert_eq!(readout.tas_mps, state.tas_mps());
        assert_eq!(readout.load_factor, state.load_factor());

        // And the fixture is discriminating: this is not the instrument feed.
        let instrument_kmh = indicators.ias_kmh().unwrap();
        assert!(
            (readout.ias_kmh().unwrap() - instrument_kmh).abs() > instrument_kmh * 0.05,
            "readout IAS {readout:?} should not be the /indicators number"
        );
        assert!(
            (readout.mach.unwrap() - indicators.mach().unwrap()).abs() > 0.02,
            "readout Mach {readout:?} should not be the /indicators number"
        );
    }
}

#[test]
fn state_supplies_the_indicators_that_need_the_flight_model() {
    // The reason the overlay polls /state at all: load factor, TAS and surface
    // positions are not in /indicators.
    let snapshot = &snapshots("pair_f16.jsonl")[0];
    let readout = snapshot.readout();
    let state = state_of(snapshot);

    assert!(readout.valid);
    assert_eq!(readout.load_factor, state.load_factor());
    assert_eq!(readout.flaps_percent, state.flaps_percent());
    assert_eq!(readout.gear_percent, state.gear_percent());
    assert_eq!(readout.aoa_deg, state.aoa_deg());
    assert_eq!(readout.throttle_percent, Some(110.0));
    assert!(readout.thrust_kgf.unwrap() > 10_000.0);
    assert_eq!(readout.oil_temperature_c, Some(94.0));
}

#[test]
fn indicators_supply_attitude_and_engine_thermal_data() {
    let snapshot = &snapshots("pair_f16.jsonl")[0];
    let readout = snapshot.readout();
    let indicators = indicators_of(snapshot);

    assert_eq!(readout.heading_deg, indicators.heading_deg());
    assert_eq!(readout.pitch_deg, indicators.pitch_deg());
    assert_eq!(
        readout.coolant_temperature_c,
        indicators.coolant_temperature_c()
    );
    assert_eq!(readout.fuel_flow_kg_min, indicators.fuel_flow_kg_min());
    // Shared values agree at altitude anyway.
    assert!((readout.altitude_m.unwrap() - 7398.0).abs() < 5.0);
    assert!((readout.vertical_speed_mps.unwrap() - 2.0).abs() < 1.0);
}

#[test]
fn speed_units_are_metric_and_convert_exactly() {
    let readout = snapshots("pair_f16.jsonl")[0].readout();

    assert!((readout.ias_kmh().unwrap() - readout.ias_mps.unwrap() * 3.6).abs() < 1e-9);
    assert!((readout.tas_kmh().unwrap() - readout.tas_mps.unwrap() * 3.6).abs() < 1e-9);
    assert!((readout.vertical_speed_kmh().unwrap() - 7.2).abs() < 0.01);
    assert!((readout.altitude_ft().unwrap() - 24_266.0).abs() < 20.0);
}

#[test]
fn schema_one_recording_falls_back_to_indicators() {
    // No /state in the frame: IAS and Mach come from `speed` and `mach`, while
    // TAS and load factor stay unknown. The overlay hides those indicators
    // instead of inventing them.
    let snapshot = &snapshots("indicators_f16.jsonl")[0];
    let readout = snapshot.readout();
    let indicators = indicators_of(snapshot);

    assert!(readout.valid);
    assert_eq!(readout.aircraft.as_deref(), Some("f_16a_block_15_adf"));
    assert_eq!(readout.ias_mps, indicators.ias_mps());
    assert_eq!(readout.mach, indicators.mach());
    assert_eq!(readout.tas_mps, None);
    assert_eq!(readout.load_factor, None);
    assert_eq!(readout.flaps_percent, indicators.number("flaps"));
    assert_eq!(
        readout.gear_percent,
        indicators.number("gears").map(|value| value * 100.0)
    );
    assert_eq!(
        readout.throttle_percent,
        indicators.number("throttle").map(|value| value * 100.0)
    );
    assert_eq!(readout.altitude_m, indicators.altitude_m());
    assert_eq!(readout.vertical_speed_mps, indicators.vertical_speed_mps());
}

#[test]
fn state_validity_wins_when_both_bodies_are_present() {
    // The hangar case: /indicators may keep `valid: true` with a zeroed
    // aircraft while /state says the player is not in a vehicle.
    let snapshot = RawSnapshot::at(
        1,
        0,
        "test",
        r#"{"valid": true, "speed": 0.0, "fuel": 0.0}"#,
    )
    .with_state(r#"{"valid": false}"#);
    assert!(!snapshot.readout().valid);
}

#[test]
fn an_empty_state_body_is_a_broken_frame() {
    // A hiccup on the game's server returned an empty `/state` while
    // `/indicators` still said `valid: true` without any of the values the HUD
    // shows. Such a frame must stay invalid instead of reading as a flight
    // with every number missing (which made values blink and restarted alerts).
    let snapshot = RawSnapshot::at(
        1,
        0,
        "test",
        r#"{"valid": true, "army": "air", "type": "f_16a", "throttle": 1.0}"#,
    )
    .with_state("");
    assert!(!snapshot.readout().valid);

    let snapshot = RawSnapshot::at(1, 0, "test", r#"{"valid": true}"#).with_state("{broken");
    assert!(!snapshot.readout().valid);
}

#[test]
fn a_frame_without_state_trusts_indicators() {
    // Schema 1 recordings have no authority to ask.
    let snapshot = RawSnapshot::at(1, 0, "test", r#"{"valid": true, "speed": 10.0}"#);
    assert!(snapshot.readout().valid);
}

#[test]
fn a_frame_without_an_aircraft_has_no_numbers() {
    let snapshot = RawSnapshot::at(1, 0, "test", r#"{"valid": false}"#);
    let readout = snapshot.readout();

    assert!(!readout.valid);
    assert_eq!(readout.aircraft, None);
    assert_eq!(readout, Readout::default());
}

#[test]
fn every_engine_is_projected_with_its_own_values() {
    let indicators =
        r#"{"valid": true, "type": "test", "water_temperature": 954, "head_temp, C": 205}"#;
    let state = r#"{"valid": true, "IAS, km/h": 500, "TAS, km/h": 600, "H, m": 1000, "Ny": 4,
        "AoS, deg": 1.5, "Wx, deg/s": 30, "Mfuel, kg": 500, "Mfuel0, kg": 1000,
        "aileron, %": 10, "elevator, %": -5, "rudder, %": 3,
        "throttle 1, %": 100, "RPM 1": 2500, "thrust 1, kgs": 1200,
        "oil temp 1, C": 80, "water temp 1, C": 90, "head temp 1, C": 200,
        "manifold pressure 1, atm": 1.1, "power 1, hp": 1000, "efficiency 1, %": 80,
        "pitch 1, deg": 20, "mixture 1, %": 90, "compressor stage 1": 1,
        "throttle 2, %": 90, "RPM 2": 2400, "thrust 2, kgs": 1100,
        "oil temp 2, C": 82, "water temp 2, C": 92, "head temp 2, C": 202,
        "manifold pressure 2, atm": 1.0, "power 2, hp": 900, "efficiency 2, %": 78,
        "pitch 2, deg": 22, "mixture 2, %": 88, "compressor stage 2": 2}"#;
    let snapshot = RawSnapshot::at(1, 0, "test", indicators).with_state(state);
    let readout = snapshot.readout();

    assert_eq!(readout.engine_count(), 2);
    let first = readout.engine_at(1).expect("engine 1");
    assert_eq!(first.rpm, Some(2500.0));
    // The instrument panel wins for engine 1: it has tenths of a degree.
    assert_eq!(first.water_temperature_c, Some(95.4));
    assert_eq!(first.head_temperature_c, Some(205.0));
    assert_eq!(first.manifold_pressure_atm, Some(1.1));
    assert_eq!(first.power_hp, Some(1000.0));
    assert_eq!(first.propeller_pitch_deg, Some(20.0));
    assert_eq!(first.mixture_percent, Some(90.0));
    assert_eq!(first.supercharger_gear, Some(1.0));

    let second = readout.engine_at(2).expect("engine 2");
    assert_eq!(second.throttle_percent, Some(90.0));
    assert_eq!(second.rpm, Some(2400.0));
    assert_eq!(second.thrust_kgf, Some(1100.0));
    assert_eq!(second.oil_temperature_c, Some(82.0));
    assert_eq!(second.water_temperature_c, Some(92.0));
    assert_eq!(second.head_temperature_c, Some(202.0));
    assert_eq!(second.manifold_pressure_atm, Some(1.0));
    assert_eq!(second.power_hp, Some(900.0));
    assert_eq!(second.efficiency_percent, Some(78.0));
    assert_eq!(second.propeller_pitch_deg, Some(22.0));
    assert_eq!(second.mixture_percent, Some(88.0));
    assert_eq!(second.supercharger_gear, Some(2.0));

    assert_eq!(readout.aos_deg, Some(1.5));
    assert_eq!(readout.roll_rate_deg_s, Some(30.0));
    assert_eq!(readout.aileron_percent, Some(10.0));
    assert_eq!(readout.elevator_percent, Some(-5.0));
    assert_eq!(readout.rudder_percent, Some(3.0));
    assert_eq!(readout.fuel_capacity_kg, Some(1000.0));
    // The flat engine-1 fields stay for compatibility.
    assert_eq!(readout.rpm, Some(2500.0));
    assert_eq!(readout.coolant_temperature_c, Some(95.4));
}
