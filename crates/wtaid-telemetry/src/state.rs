//! Parsing of the `/state` payload.
//!
//! `/indicators` describes instruments; `/state` describes the flight model. It
//! is a much smaller object (about 450 bytes) with unit suffixes baked into the
//! key names and engine values numbered per engine:
//!
//! ```json
//! {
//!   "valid": true,
//!   "H, m": 3363, "TAS, km/h": 1119, "IAS, km/h": 946, "M": 0.95,
//!   "AoA, deg": -0.4, "AoS, deg": 0.3, "Ny": 0.96, "Vy, m/s": 85.5,
//!   "Wx, deg/s": 2, "Mfuel, kg": 2908, "Mfuel0, kg": 6393,
//!   "throttle 1, %": 110, "RPM 1": 13100, "thrust 1, kgs": 10734,
//!   "oil temp 1, C": 99, "power 1, hp": 0.0, "efficiency 1, %": 0
//! }
//! ```
//!
//! This is the payload that makes a HUD possible without guessing: it has true
//! airspeed, indicated airspeed and load factor as separate numbers. The values
//! are rounded (altitude to metres, speeds to km/h, `Ny` to 0.01), so use
//! `/indicators` when precision matters and `/state` when a derived value is
//! needed.
//!
//! Keys are normalised with the same rules as `/indicators`, so
//! `"TAS, km/h"` becomes `tas` with unit `km/h`, and `"RPM 1"` becomes `rpm_1`.

use crate::error::TelemetryError;
use crate::indicators::{Field, Indicators};

/// One engine as reported by `/state`.
///
/// Jet engines fill only `rpm`, `thrust_kg` and `oil_temperature_c`; propeller
/// engines add `power_hp`, `manifold_atm` and `efficiency_percent`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Engine {
    /// 1-based index, matching the number in `"RPM 1"`.
    pub index: usize,
    /// `throttle N, %` — 110 means afterburner.
    pub throttle_percent: Option<f64>,
    /// `power N, hp` — 0 for jets.
    pub power_hp: Option<f64>,
    /// `RPM N`.
    pub rpm: Option<f64>,
    /// `manifold pressure N, atm` — 1.0 for jets.
    pub manifold_atm: Option<f64>,
    /// `oil temp N, C`.
    pub oil_temperature_c: Option<f64>,
    /// `thrust N, kgs` — kilogram-force.
    pub thrust_kg: Option<f64>,
    /// `efficiency N, %` — 0 for jets.
    pub efficiency_percent: Option<f64>,
    /// `water temp N, C` — coolant temperature.
    pub water_temperature_c: Option<f64>,
    /// `head temp N, C` — cylinder-head temperature.
    pub head_temperature_c: Option<f64>,
    /// `pitch N, deg` — propeller pitch.
    pub propeller_pitch_deg: Option<f64>,
    /// `mixture N, %`.
    pub mixture_percent: Option<f64>,
    /// `compressor stage N` — supercharger gear.
    pub supercharger_gear: Option<f64>,
}

/// A parsed `/state` payload.
#[derive(Debug, Clone)]
pub struct FlightState {
    inner: Indicators,
}

impl FlightState {
    /// Parse a raw `/state` response body.
    ///
    /// # Errors
    ///
    /// Same conditions as [`Indicators::parse`].
    pub fn parse(body: &str) -> Result<Self, TelemetryError> {
        Ok(Self {
            inner: Indicators::parse(body)?,
        })
    }

    /// Wrap an already parsed payload.
    #[must_use]
    pub fn from_indicators(inner: Indicators) -> Self {
        Self { inner }
    }

    /// The underlying normalised field map.
    #[must_use]
    pub fn raw(&self) -> &Indicators {
        &self.inner
    }

    /// `valid` — `false` outside an aircraft, same meaning as in `/indicators`.
    #[must_use]
    pub fn valid(&self) -> bool {
        self.inner.valid()
    }

    /// True airspeed in km/h (`TAS, km/h`).
    #[must_use]
    pub fn tas_kmh(&self) -> Option<f64> {
        self.inner.number("tas")
    }

    /// True airspeed in m/s.
    #[must_use]
    pub fn tas_mps(&self) -> Option<f64> {
        self.tas_kmh().map(|tas| tas / 3.6)
    }

    /// Indicated airspeed in km/h (`IAS, km/h`).
    #[must_use]
    pub fn ias_kmh(&self) -> Option<f64> {
        self.inner.number("ias")
    }

    /// Indicated airspeed in m/s.
    #[must_use]
    pub fn ias_mps(&self) -> Option<f64> {
        self.ias_kmh().map(|ias| ias / 3.6)
    }

    /// Mach number (`M`).
    #[must_use]
    pub fn mach(&self) -> Option<f64> {
        self.inner.number("m")
    }

    /// Barometric altitude in metres (`H, m`).
    #[must_use]
    pub fn altitude_m(&self) -> Option<f64> {
        self.inner.number("h")
    }

    /// Barometric altitude in feet.
    #[must_use]
    pub fn altitude_ft(&self) -> Option<f64> {
        self.altitude_m()
            .map(|metres| metres / crate::indicators::FEET_TO_METRES)
    }

    /// Load factor in g (`Ny`). The one number a HUD cannot do without.
    #[must_use]
    pub fn load_factor(&self) -> Option<f64> {
        self.inner.number("ny")
    }

    /// Vertical speed in m/s (`Vy, m/s`).
    #[must_use]
    pub fn vertical_speed_mps(&self) -> Option<f64> {
        self.inner.number("vy")
    }

    /// Angle of attack in degrees (`AoA, deg`).
    #[must_use]
    pub fn aoa_deg(&self) -> Option<f64> {
        self.inner.number("aoa")
    }

    /// Angle of sideslip in degrees (`AoS, deg`).
    #[must_use]
    pub fn aos_deg(&self) -> Option<f64> {
        self.inner.number("aos")
    }

    /// Angular rate in degrees per second (`Wx, deg/s`).
    #[must_use]
    pub fn roll_rate_deg_s(&self) -> Option<f64> {
        self.inner.number("wx")
    }

    /// Remaining fuel in kilograms (`Mfuel, kg`).
    #[must_use]
    pub fn fuel_kg(&self) -> Option<f64> {
        self.inner.number("mfuel")
    }

    /// Fuel capacity in kilograms (`Mfuel0, kg`).
    #[must_use]
    pub fn fuel_capacity_kg(&self) -> Option<f64> {
        self.inner.number("mfuel0")
    }

    /// Flaps position in percent (`flaps, %`).
    #[must_use]
    pub fn flaps_percent(&self) -> Option<f64> {
        self.inner.number("flaps")
    }

    /// Landing gear extension in percent (`gear, %`).
    #[must_use]
    pub fn gear_percent(&self) -> Option<f64> {
        self.inner.number("gear")
    }

    /// Airbrake extension in percent (`airbrake, %`).
    #[must_use]
    pub fn airbrake_percent(&self) -> Option<f64> {
        self.inner.number("airbrake")
    }

    /// Aileron input in percent (`aileron, %`).
    #[must_use]
    pub fn aileron_percent(&self) -> Option<f64> {
        self.inner.number("aileron")
    }

    /// Elevator input in percent (`elevator, %`).
    #[must_use]
    pub fn elevator_percent(&self) -> Option<f64> {
        self.inner.number("elevator")
    }

    /// Rudder input in percent (`rudder, %`).
    #[must_use]
    pub fn rudder_percent(&self) -> Option<f64> {
        self.inner.number("rudder")
    }

    /// One engine by 1-based index.
    #[must_use]
    pub fn engine(&self, index: usize) -> Option<Engine> {
        // One reusable key buffer instead of twelve format! allocations per
        // engine per telemetry frame.
        use std::fmt::Write as _;

        let mut key = String::with_capacity(32);
        let mut number = |field: &str| {
            key.clear();
            let _ = write!(key, "{field}_{index}");
            self.inner.number(&key)
        };
        let engine = Engine {
            index,
            throttle_percent: number("throttle"),
            power_hp: number("power"),
            rpm: number("rpm"),
            manifold_atm: number("manifold_pressure"),
            oil_temperature_c: number("oil_temp"),
            thrust_kg: number("thrust"),
            efficiency_percent: number("efficiency"),
            water_temperature_c: number("water_temp"),
            head_temperature_c: number("head_temp"),
            propeller_pitch_deg: number("pitch"),
            mixture_percent: number("mixture"),
            supercharger_gear: number("compressor_stage"),
        };
        // A sparse frame for a 4-engine bomber still has at least one value.
        let present = engine.throttle_percent.is_some()
            || engine.rpm.is_some()
            || engine.thrust_kg.is_some()
            || engine.power_hp.is_some();
        present.then_some(engine)
    }

    /// All engines, in index order.
    #[must_use]
    pub fn engines(&self) -> Vec<Engine> {
        let indices: std::collections::BTreeSet<usize> =
            self.inner.names().filter_map(engine_index).collect();
        indices
            .into_iter()
            .filter_map(|index| self.engine(index))
            .collect()
    }

    /// Number of engines reported.
    #[must_use]
    pub fn engine_count(&self) -> usize {
        self.engines().len()
    }

    /// Look up a field by normalised name.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.inner.field(name)
    }

    /// All fields in stable (sorted) order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Field)> {
        self.inner.iter()
    }

    /// Number of distinct fields.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// `true` if the payload contained no usable fields.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Size of the original response body in bytes.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.inner.bytes()
    }
}

/// Index of an engine field such as `throttle_2`, if the suffix is numeric.
fn engine_index(name: &str) -> Option<usize> {
    let (base, digits) = name.rsplit_once('_')?;
    let index: usize = digits.parse().ok()?;
    let known = matches!(
        base,
        "throttle"
            | "power"
            | "rpm"
            | "manifold_pressure"
            | "oil_temp"
            | "thrust"
            | "efficiency"
            | "water_temp"
            | "head_temp"
            | "pitch"
            | "mixture"
            | "compressor_stage"
    );
    (known && index > 0).then_some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One real response from War Thunder 2.61.0.55, F-16A ADF.
    const JET: &str = r#"{"valid": true, "aileron, %": 0, "elevator, %": -2, "rudder, %": 3,
        "flaps, %": 0, "gear, %": 0, "airbrake, %": 0, "H, m": 3363, "TAS, km/h": 1119,
        "IAS, km/h": 946, "M": 0.95, "AoA, deg": -0.4, "AoS, deg": 0.3, "Ny": 0.96,
        "Vy, m/s": 85.5, "Wx, deg/s": 2, "Mfuel, kg": 2908, "Mfuel0, kg": 6393,
        "throttle 1, %": 110, "power 1, hp": 0.0, "RPM 1": 13100,
        "manifold pressure 1, atm": 1.0, "oil temp 1, C": 99, "thrust 1, kgs": 10734,
        "efficiency 1, %": 0}"#;

    #[test]
    fn reads_the_flight_model_numbers() {
        let state = FlightState::parse(JET).unwrap();

        assert!(state.valid());
        assert_eq!(state.tas_kmh(), Some(1119.0));
        assert_eq!(state.ias_kmh(), Some(946.0));
        assert_eq!(state.mach(), Some(0.95));
        assert_eq!(state.altitude_m(), Some(3363.0));
        assert!((state.altitude_ft().unwrap() - 11033.5).abs() < 0.1);
        assert_eq!(state.load_factor(), Some(0.96));
        assert_eq!(state.vertical_speed_mps(), Some(85.5));
        assert_eq!(state.fuel_kg(), Some(2908.0));
        assert_eq!(state.flaps_percent(), Some(0.0));
        assert_eq!(state.elevator_percent(), Some(-2.0));
    }

    #[test]
    fn units_are_split_off_engine_keys() {
        let state = FlightState::parse(JET).unwrap();
        let engine = state.engine(1).unwrap();

        assert_eq!(engine.index, 1);
        assert_eq!(engine.throttle_percent, Some(110.0));
        assert_eq!(engine.rpm, Some(13_100.0));
        assert_eq!(engine.manifold_atm, Some(1.0));
        assert_eq!(engine.oil_temperature_c, Some(99.0));
        assert_eq!(engine.thrust_kg, Some(10_734.0));
        assert_eq!(engine.power_hp, Some(0.0));
        assert_eq!(engine.efficiency_percent, Some(0.0));
        assert_eq!(state.engine_count(), 1);
    }

    #[test]
    fn reads_a_twin_engine_aircraft() {
        let state = FlightState::parse(
            r#"{"valid": true, "RPM 1": 2300, "RPM 2": 2350,
                "throttle 1, %": 100, "throttle 2, %": 95,
                "manifold pressure 1, atm": 1.2, "manifold pressure 2, atm": 1.1}"#,
        )
        .unwrap();

        assert_eq!(state.engine_count(), 2);
        assert_eq!(state.engine(1).unwrap().rpm, Some(2300.0));
        assert_eq!(state.engine(2).unwrap().rpm, Some(2350.0));
        assert_eq!(state.engine(2).unwrap().throttle_percent, Some(95.0));
    }

    #[test]
    fn a_hangar_frame_is_not_valid_and_has_no_engines() {
        let state = FlightState::parse(r#"{"valid": false}"#).unwrap();
        assert!(!state.valid());
        assert_eq!(state.load_factor(), None);
        assert!(state.engines().is_empty());
    }

    #[test]
    fn unknown_fields_are_kept() {
        let state = FlightState::parse(r#"{"valid": true, "Ny": 1.5, "future": 7}"#).unwrap();
        assert_eq!(state.field("future").unwrap().number(), Some(7.0));
    }
}
