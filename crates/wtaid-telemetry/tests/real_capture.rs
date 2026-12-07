//! Invariants confirmed against real captures.
//!
//! Two recordings, both from War Thunder 2.61.0.55 on an F-16A ADF
//! (`f_16a_block_15_adf`):
//!
//! * `indicators_f16.jsonl` — 20 frames at 20 Hz from a climb between 1100 and
//!   1250 ft. Instrument payload only (schema 1).
//! * `pair_f16.jsonl` — 20 frames at 20 Hz from supersonic flight at 24 266 ft,
//!   with both `/indicators` and `/state` (schema 2). The game was paused while
//!   this was recorded, so the frames repeat; the values are what matter.
//! * `low_altitude_f16.jsonl` — 8 frames from the same 90 s sortie at about
//!   580 m, where the game's air was far from ISA. `speed` and `IAS, km/h`
//!   disagree by 9% there, which pins down what each number actually is.
//!
//! The analysis behind the assertions is in `docs/telemetry.md`. These tests are
//! the contract between the game and the indicator engine: if a patch changes a
//! unit, one of them fails instead of the HUD silently showing nonsense.
//!
//! The pairing matters. An earlier version of this file asserted that `speed`
//! was true airspeed and that altitude was in metres, and it passed: at low
//! altitude those two errors almost cancel, so the fixture could not tell the
//! difference. The high-altitude frame (1106 km/h IAS against 1630 km/h TAS) and
//! the `/state` numbers are what make the check decisive.

use std::path::PathBuf;

use wtaid_telemetry::{FlightState, Indicators, Poll, ReplaySource, TelemetrySource};

struct Frame {
    t_ms: u64,
    indicators: Indicators,
    state: Option<FlightState>,
}

fn load(fixture: &str) -> Vec<Frame> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(fixture);
    let mut source = ReplaySource::open(path)
        .expect("fixture is missing")
        .instant();

    let mut frames = Vec::new();
    while let Poll::Data(snapshot) = source.poll().expect("fixture is broken") {
        frames.push(Frame {
            t_ms: snapshot.fetched_at_ms,
            indicators: snapshot.indicators().expect("frame is broken"),
            state: snapshot
                .flight_state()
                .map(|state| state.expect("state body is broken")),
        });
    }
    assert!(!frames.is_empty(), "fixture {fixture} has no frames");
    frames
}

fn pair() -> Vec<Frame> {
    load("pair_f16.jsonl")
}

fn instruments() -> Vec<Frame> {
    load("indicators_f16.jsonl")
}

fn low_altitude() -> Vec<Frame> {
    load("low_altitude_f16.jsonl")
}

/// International Standard Atmosphere temperature at the given altitude.
fn isa_temperature(altitude_m: f64) -> f64 {
    288.15 - 0.0065 * altitude_m.clamp(0.0, 11_000.0)
}

/// International Standard Atmosphere pressure at the given altitude.
fn isa_pressure(altitude_m: f64) -> f64 {
    if altitude_m < 11_000.0 {
        101_325.0 * (1.0 - 2.255_77e-5 * altitude_m).powf(5.255_88)
    } else {
        22_632.0 * (-(altitude_m - 11_000.0) / 6341.6).exp()
    }
}

/// Equivalent airspeed: TAS scaled to sea-level density.
fn equivalent_airspeed(tas_mps: f64, density: f64) -> f64 {
    tas_mps * (density / 1.225).sqrt()
}

fn state(frame: &Frame) -> &FlightState {
    frame.state.as_ref().expect("this fixture has /state")
}

/// International Standard Atmosphere sound speed.
fn isa_sound_speed(altitude_m: f64) -> f64 {
    let temperature = 288.15 - 0.0065 * altitude_m.clamp(0.0, 11_000.0);
    20.0468 * temperature.sqrt()
}

#[test]
fn identifies_the_aircraft_and_the_nation() {
    let frame = &instruments()[0];
    assert!(frame.indicators.valid());
    assert_eq!(frame.indicators.aircraft_type(), Some("f_16a_block_15_adf"));
    // `army` is the vehicle class here ("air"), not the nation, despite the name.
    assert_eq!(frame.indicators.army(), Some("air"));
    assert_eq!(
        frame.indicators.len(),
        65,
        "payload shape changed, re-read docs/telemetry.md"
    );
}

#[test]
fn speed_matches_state_ias_in_standard_air() {
    // At 24 266 ft the game's air is within a few kelvin of ISA, so the two
    // equivalent airspeeds coincide: 307.540375 * 3.6 = 1107.1 km/h against a
    // reported 1106 km/h. Near the ground they do not — see the density test.
    for frame in pair() {
        let speed_kmh = frame.indicators.ias_kmh().expect("speed");
        let reported = state(&frame).ias_kmh().expect("IAS");

        assert!(
            (speed_kmh - reported).abs() < 3.0,
            "speed*3.6 = {speed_kmh:.1} km/h but /state says IAS {reported:.0} km/h"
        );
    }
}

#[test]
fn state_ias_is_standard_atmosphere_equivalent_airspeed() {
    // `/state` IAS is exactly TAS scaled from ISA density at the reported
    // altitude, with no compressibility correction: over the 90 s sortie the
    // mean error of this formula was 0.4 km/h (max 1.7).
    for frame in pair().into_iter().chain(low_altitude()) {
        let state = state(&frame);
        let tas = state.tas_mps().expect("TAS");
        let altitude = state.altitude_m().expect("H");
        let density = isa_pressure(altitude) / (287.05 * isa_temperature(altitude));
        let expected = equivalent_airspeed(tas, density);
        let reported = state.ias_mps().expect("IAS");

        assert!(
            (expected - reported).abs() < 2.0,
            "{tas:.1} m/s TAS at {altitude:.0} m is {expected:.1} m/s EAS, \
             but /state says IAS {reported:.1} m/s"
        );
    }
}

#[test]
fn speed_uses_actual_density_not_isa() {
    // Both numbers are equivalent airspeed; they differ only in which density
    // is used. `speed / IAS = sqrt(rho_actual / rho_isa) = sqrt(T_isa / T_actual)`
    // and `T_actual` is recoverable from the reported TAS and Mach, so no
    // pressure model is needed here.
    let frames = low_altitude();
    let mut saw_divergence = false;

    for frame in &frames {
        let state = state(frame);
        let speed = frame.indicators.ias_mps().expect("speed");
        let ias = state.ias_mps().expect("IAS");
        let tas = state.tas_mps().expect("TAS");
        let mach = frame.indicators.mach().expect("mach");
        let altitude = state.altitude_m().expect("H");

        let actual_temperature = tas * tas / (1.4 * 287.05 * mach * mach);
        let expected_ratio = (isa_temperature(altitude) / actual_temperature).sqrt();
        let ratio = speed / ias;

        assert!(
            (ratio - expected_ratio).abs() < 0.01,
            "speed/IAS = {ratio:.4} but the air temperature implies {expected_ratio:.4}"
        );
        saw_divergence |= (ratio - 1.0).abs() > 0.05;
    }

    assert!(
        saw_divergence,
        "fixture is not warm enough to tell the two densities apart"
    );
}

#[test]
fn speed_is_not_true_airspeed() {
    // The same frame at 24 266 ft: IAS 1106 km/h, TAS 1630 km/h. Reading `speed`
    // as TAS would be off by 47%, so the two are impossible to confuse once the
    // aircraft is high and fast.
    for frame in pair() {
        let derived = frame.indicators.ias_kmh().expect("speed");
        let tas = state(&frame).tas_kmh().expect("TAS");

        assert!(
            (tas - derived).abs() / tas > 0.2,
            "IAS {derived:.0} and TAS {tas:.0} are too close to tell apart"
        );
    }
}

#[test]
fn altitude_is_in_feet() {
    // The altimeter is imperial even though the rest of the world is metric:
    // altitude_10k * 0.3048 = H, m. The remaining difference is rounding
    // (H is an integer number of metres).
    for frame in pair() {
        let feet = frame.indicators.altitude_ft().expect("altitude_10k");
        let metres = frame.indicators.altitude_m().expect("altitude");
        let reported = state(&frame).altitude_m().expect("H");

        assert!(feet > 10_000.0, "fixture should be high enough to wrap");
        assert!(
            (metres - reported).abs() < 5.0,
            "{feet:.1} ft = {metres:.1} m but /state says H = {reported:.0} m"
        );
    }
}

#[test]
fn mach_matches_the_state_endpoint_in_standard_air() {
    // At 24 266 ft the air is within a few kelvin of ISA, so the two Mach
    // numbers agree. At 580 m they do not: /state normalises to ISA, the
    // instrument feed uses the actual speed of sound.
    for frame in pair() {
        let mach = frame.indicators.mach().expect("mach");
        let reported = state(&frame).mach().expect("M");
        assert!(
            (mach - reported).abs() < 0.01,
            "mach {mach:.3} but /state says M = {reported:.2}"
        );
    }
}

#[test]
fn state_mach_uses_the_standard_atmosphere() {
    // `/state` M is TAS divided by the ISA sound speed at the reported altitude,
    // not by the actual speed of sound. On the warm low-altitude frames that is
    // 0.55 where the instrument feed reports 0.49.
    for frame in pair().into_iter().chain(low_altitude()) {
        let state = state(&frame);
        let tas = state.tas_mps().expect("TAS");
        let altitude = state.altitude_m().expect("H");
        let expected = tas / isa_sound_speed(altitude);
        let reported = state.mach().expect("M");

        assert!(
            (expected - reported).abs() < 0.01,
            "{tas:.1} m/s at {altitude:.0} m is M {expected:.3} against ISA, \
             but /state says M = {reported:.2}"
        );
    }
}

#[test]
fn mach_agrees_with_true_airspeed_and_isa() {
    // Independent cross-check: Mach times the ISA sound speed at the reported
    // altitude must reproduce the true airspeed from `/state`.
    for frame in pair() {
        let mach = frame.indicators.mach().expect("mach");
        let altitude = frame.indicators.altitude_m().expect("altitude");
        let tas = state(&frame).tas_mps().expect("TAS");

        assert!(
            (mach * isa_sound_speed(altitude) - tas).abs() < tas * 0.05,
            "M {mach:.3} at {altitude:.0} m does not explain TAS {tas:.0} m/s"
        );
    }
}

#[test]
fn altimeter_drums_wrap_the_full_altitude() {
    // altitude_10k is the full value; altitude_hour and altitude_min are the
    // same number with its last four and three digits. They are not duplicates
    // of each other, they are digits of one counter. Below 10 000 ft the first
    // two happen to look identical.
    for frame in pair().into_iter().chain(instruments()) {
        let full = frame.indicators.altitude_ft().expect("altitude_10k");
        let hour = frame.indicators.number("altitude_hour").expect("hour");
        let minute = frame.indicators.number("altitude_min").expect("min");

        assert!(
            (hour - full.rem_euclid(10_000.0)).abs() < 0.01,
            "{full} ft -> hour drum {hour}"
        );
        assert!(
            (minute - full.rem_euclid(1_000.0)).abs() < 0.01,
            "{full} ft -> minute drum {minute}"
        );
        assert_eq!(frame.indicators.number("altitude1_10k"), Some(full));
    }
}

#[test]
fn vertical_speed_is_metres_per_second() {
    // vario in m/s against the derivative of the altitude. In feet the two
    // agree; read the altitude as metres and the error is roughly 3.3x larger,
    // which is what the second number below shows.
    let frames = instruments();
    let derivative: Vec<(f64, f64)> = frames
        .windows(2)
        .map(|pair| {
            let seconds = (pair[1].t_ms - pair[0].t_ms) as f64 / 1000.0;
            let metres =
                pair[1].indicators.altitude_m().unwrap() - pair[0].indicators.altitude_m().unwrap();
            let vario = pair[0].indicators.vertical_speed_mps().unwrap();
            (vario, metres / seconds)
        })
        .collect();

    assert!(derivative.len() >= 10);
    let error_as_feet: f64 = derivative
        .iter()
        .map(|(vario, rate)| (vario - rate).abs())
        .sum::<f64>()
        / derivative.len() as f64;
    let error_as_metres: f64 = derivative
        .iter()
        .map(|(vario, rate)| (vario - rate * 3.280_84).abs())
        .sum::<f64>()
        / derivative.len() as f64;

    assert!(
        error_as_feet < 20.0,
        "vario does not match d(altitude in ft)/dt: {error_as_feet:.1} m/s"
    );
    assert!(
        error_as_metres > error_as_feet * 3.0,
        "the fixture cannot tell feet from metres ({error_as_feet:.1} vs {error_as_metres:.1})"
    );
}

#[test]
fn fuel_is_kilograms_and_consumption_is_kilograms_per_minute() {
    // F-16 internal fuel is about 3.2 t: not 3200 lb (1450 kg), not a percent.
    for frame in pair() {
        let fuel = frame.indicators.fuel_kg().expect("fuel");
        assert!((0.0..=6400.0).contains(&fuel), "fuel = {fuel}");
        assert!(
            (fuel - state(&frame).fuel_kg().expect("Mfuel")).abs() < 2.0,
            "fuel and Mfuel disagree"
        );
    }

    // 20 frames span about one second, so the integrated burn rate is a fair
    // reference for the instantaneous reported value.
    let frames = instruments();
    let start = frames.first().unwrap().indicators.fuel_kg().unwrap();
    let end = frames.last().unwrap().indicators.fuel_kg().unwrap();
    let span_seconds = (frames.last().unwrap().t_ms - frames.first().unwrap().t_ms) as f64 / 1000.0;
    assert!(end < start, "fuel should decrease while the engine runs");

    let burned_per_minute = (start - end) / span_seconds * 60.0;
    let reported: f64 = frames
        .iter()
        .filter_map(|frame| frame.indicators.fuel_flow_kg_min())
        .sum::<f64>()
        / frames.len() as f64;

    assert!(
        (burned_per_minute - reported).abs() < reported * 0.15,
        "burned {burned_per_minute:.1} kg/min, reported {reported:.1} kg/min"
    );
}

#[test]
fn temperatures_are_tenths_of_a_degree_celsius() {
    // A raw value of 954 is not 954 °C; it is 95.4 °C. `/state` reports the same
    // engine as `oil temp 1, C` = 94.
    for frame in pair() {
        let celsius = frame.indicators.coolant_temperature_c().expect("water");
        let reported = state(&frame)
            .engine(1)
            .and_then(|engine| engine.oil_temperature_c)
            .expect("oil temp");
        assert!((20.0..130.0).contains(&celsius), "coolant = {celsius}");
        assert!(
            (celsius - reported).abs() < 5.0,
            "water {celsius:.1} C vs oil {reported:.0} C"
        );
    }
}

#[test]
fn state_exposes_what_indicators_lacks() {
    // The reason /state is polled at all: true airspeed, load factor and flaps
    // exist there and nowhere in /indicators.
    for frame in pair() {
        let state = state(&frame);
        assert!(state.valid());
        assert!(state.tas_kmh().unwrap() > 0.0);
        assert!((0.0..12.0).contains(&state.load_factor().unwrap()));
        assert!(state.flaps_percent().is_some());
        assert!(state.gear_percent().is_some());
        assert_eq!(state.fuel_capacity_kg(), Some(6393.0));

        let engine = state.engine(1).expect("engine 1");
        assert!((1000.0..20_000.0).contains(&engine.rpm.unwrap()));
        assert_eq!(engine.throttle_percent, Some(110.0));
    }
}

#[test]
fn shared_values_agree_between_the_two_endpoints() {
    // Frames are one poll, so the two bodies describe the same instant. Anything
    // that disagrees here is a bug in the pairing, not in the game.
    for frame in pair() {
        let state = state(&frame);
        let close = |a: Option<f64>, b: Option<f64>, tolerance: f64| {
            (a.expect("indicators field") - b.expect("state field")).abs() < tolerance
        };

        assert!(close(
            frame.indicators.vertical_speed_mps(),
            state.vertical_speed_mps(),
            1.0
        ));
        assert!(close(
            frame.indicators.number("rpm"),
            state.engine(1).and_then(|e| e.rpm),
            20.0
        ));
        assert!(close(frame.indicators.number("aoa"), state.aoa_deg(), 0.1));
        // `throttle` is a 0..1 lever in /indicators and a percentage in /state.
        assert!(close(
            frame.indicators.number("throttle").map(|t| t * 100.0),
            state.engine(1).and_then(|e| e.throttle_percent),
            1.0
        ));
    }
}

#[test]
fn indicators_have_no_true_airspeed_or_load_factor() {
    // Documented as a known limitation rather than an oversight: `/indicators`
    // does not expose TAS, IAS, G-load, flaps or a field literally called
    // `altitude`. If this ever fails, the endpoint grew them and the derived
    // values can be replaced.
    let frame = &instruments()[0];
    assert!(frame.indicators.field("tas").is_none());
    assert!(frame.indicators.field("ias").is_none());
    assert!(frame.indicators.field("g_load").is_none());
    assert!(frame.indicators.field("ny").is_none());
    assert!(frame.indicators.field("flaps").is_none());
    assert!(frame.indicators.field("altitude").is_none());
}
