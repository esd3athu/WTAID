//! One telemetry frame reduced to the numbers the HUD draws.
//!
//! The two endpoints use two different atmosphere models, so an indicator must
//! never mix them (see `docs/telemetry.md`). [`Readout`] fixes the choice for
//! us: the airspeed group — IAS, Mach, TAS — and everything dynamic comes from
//! `/state`, while `/indicators` supplies attitude, heading, fuel flow and
//! coolant temperature, and is the fallback for IAS/Mach when a recording has
//! no `/state` body (schema 1).
//!
//! `/state` rounds its numbers (km/h, 0.01 Mach, whole metres) and normalises
//! IAS and Mach to the standard atmosphere, so in warm air near the ground they
//! differ from `/indicators` `speed`/`mach`. That is deliberate: one coherent
//! airspeed group is worth more on a HUD than the last digit.
//!
//! Speeds are stored in m/s and also available in km/h, because both units are
//! used on screen. Altitudes are stored in metres, with feet on request, since
//! the game's altimeter is imperial.

use crate::indicators::{FEET_TO_METRES, Indicators};
use crate::source::RawSnapshot;
use crate::state::FlightState;

/// One engine reduced to the numbers the HUD can draw.
///
/// Engine 1 also exists in the flat fields of [`Readout`] for compatibility;
/// this struct carries the same values for every reported engine.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EngineReadout {
    /// 1-based engine number, matching the number in `RPM 2`.
    pub index: usize,
    /// Throttle, percent; 110 means afterburner.
    pub throttle_percent: Option<f64>,
    /// RPM.
    pub rpm: Option<f64>,
    /// Thrust, kilogram-force.
    pub thrust_kgf: Option<f64>,
    /// Oil temperature, °C.
    pub oil_temperature_c: Option<f64>,
    /// Coolant/water temperature, °C.
    pub water_temperature_c: Option<f64>,
    /// Cylinder-head temperature, °C.
    pub head_temperature_c: Option<f64>,
    /// Manifold pressure, atm.
    pub manifold_pressure_atm: Option<f64>,
    /// Power, hp.
    pub power_hp: Option<f64>,
    /// Propeller efficiency, percent.
    pub efficiency_percent: Option<f64>,
    /// Propeller pitch, degrees.
    pub propeller_pitch_deg: Option<f64>,
    /// Mixture, percent.
    pub mixture_percent: Option<f64>,
    /// Supercharger gear, or `None` when the aircraft does not report one.
    pub supercharger_gear: Option<f64>,
}

/// Everything the HUD needs from one frame, in canonical units.
///
/// Every field is optional: the game may omit a field after a patch, and a
/// recording may lack `/state`. A missing value must hide an indicator, never
/// crash the overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Readout {
    /// Player is in an aircraft. `/state` decides when the frame has one; a
    /// schema-1 frame without `/state` falls back to `/indicators` `valid`.
    pub valid: bool,
    /// Internal aircraft id from `/indicators` `type`, e.g.
    /// `f_16a_block_15_adf`. Used for optional per-aircraft profiles.
    pub aircraft: Option<String>,
    /// Indicated airspeed, m/s. Source: `/state` `IAS, km/h`.
    pub ias_mps: Option<f64>,
    /// True airspeed, m/s. Source: `/state` `TAS, km/h`.
    pub tas_mps: Option<f64>,
    /// Mach number. Source: `/state` `M`.
    pub mach: Option<f64>,
    /// Barometric altitude, m. Source: `/state` `H, m`.
    pub altitude_m: Option<f64>,
    /// Vertical speed, m/s. Source: `/state` `Vy, m/s`.
    pub vertical_speed_mps: Option<f64>,
    /// Load factor, g. Source: `/state` `Ny`.
    pub load_factor: Option<f64>,
    /// Angle of attack, degrees. Source: `/state` `AoA, deg`.
    pub aoa_deg: Option<f64>,
    /// Heading, degrees. Source: `/indicators` `compass`.
    pub heading_deg: Option<f64>,
    /// Pitch, degrees, positive nose down. Source: `/indicators`.
    pub pitch_deg: Option<f64>,
    /// Fuel on board, kg. Source: `/indicators` `fuel`, falling back to
    /// `/state` `Mfuel, kg`. The instrument value has three decimals; the
    /// `/state` one is whole kilograms, which is too coarse to differentiate
    /// over a few seconds.
    pub fuel_kg: Option<f64>,
    /// Fuel flow, kg/min. Source: `/indicators` `fuel_consume`.
    pub fuel_flow_kg_min: Option<f64>,
    /// Flaps, percent. Source: `/state` `flaps, %`.
    pub flaps_percent: Option<f64>,
    /// Gear extension, percent. Source: `/state` `gear, %`.
    pub gear_percent: Option<f64>,
    /// Airbrake, percent. Source: `/state` `airbrake, %`.
    pub airbrake_percent: Option<f64>,
    /// Engine 1 throttle, percent; 110 means afterburner.
    pub throttle_percent: Option<f64>,
    /// Engine 1 rpm.
    pub rpm: Option<f64>,
    /// Engine 1 thrust, kilogram-force.
    pub thrust_kgf: Option<f64>,
    /// Engine 1 oil temperature, °C.
    pub oil_temperature_c: Option<f64>,
    /// Engine coolant temperature, °C (engine 1; see [`Readout::engines`]).
    pub coolant_temperature_c: Option<f64>,
    /// Cylinder-head temperature, °C (engine 1; see [`Readout::engines`]).
    pub head_temperature_c: Option<f64>,
    /// Angle of sideslip, degrees. Source: `/state` `AoS, deg`.
    pub aos_deg: Option<f64>,
    /// Roll angle, degrees. Source: `/indicators` `aviahorizon_roll` or `bank`.
    pub roll_angle_deg: Option<f64>,
    /// Roll rate, degrees per second. Source: `/state` `Wx, deg/s`.
    pub roll_rate_deg_s: Option<f64>,
    /// Radar altitude, metres. Source: `RALT` when the game provides it.
    pub radar_altitude_m: Option<f64>,
    /// Aileron input, percent.
    pub aileron_percent: Option<f64>,
    /// Elevator input, percent.
    pub elevator_percent: Option<f64>,
    /// Rudder input, percent.
    pub rudder_percent: Option<f64>,
    /// Radiator position, percent.
    pub radiator_percent: Option<f64>,
    /// Oil radiator position, percent.
    pub oil_radiator_percent: Option<f64>,
    /// Wing sweep, percent.
    pub wing_sweep_percent: Option<f64>,
    /// Wing sweep lever, percent.
    pub wing_sweep_lever_percent: Option<f64>,
    /// Nozzle angle, degrees.
    pub nozzle_deg: Option<f64>,
    /// Supercharger gear (engine 1).
    pub supercharger_gear: Option<f64>,
    /// Fuel capacity, kg. Source: `/state` `Mfuel0, kg`.
    pub fuel_capacity_kg: Option<f64>,
    /// All engines in 1-based order; index 0 is engine 1.
    pub engines: Vec<EngineReadout>,
}

impl Readout {
    /// Reduce a raw frame to the HUD model.
    #[must_use]
    pub fn from_snapshot(snapshot: &RawSnapshot) -> Self {
        let indicators = snapshot.indicators().ok();
        // Keep an explicitly invalid `/state`: it is the authority on whether
        // the player is in an aircraft, and some builds keep `valid: true` in
        // `/indicators` while parked in the hangar.
        let flight_state = snapshot.flight_state();
        // A `/state` body that was polled but cannot be parsed (an empty reply
        // during a server hiccup) is a broken frame, not proof of a missing
        // aircraft: falling back to `/indicators` would mark the frame valid
        // while every value the HUD shows is missing, which made the numbers
        // blink and restarted alerts mid-cycle.
        let state_broken = matches!(flight_state, Some(Err(_)));
        let state = flight_state.and_then(|parsed| parsed.ok());

        // `/state` first for the airspeed group: IAS, Mach and TAS must come
        // from one atmosphere model. `/indicators` is only the fallback for old
        // recordings, never a second opinion.
        let ias_mps = state
            .as_ref()
            .and_then(FlightState::ias_mps)
            .or_else(|| indicators.as_ref().and_then(Indicators::ias_mps));
        let mach = state
            .as_ref()
            .and_then(FlightState::mach)
            .or_else(|| indicators.as_ref().and_then(Indicators::mach));

        let number = |name: &str| {
            indicators
                .as_ref()
                .and_then(|indicators| indicators.number(name))
        };
        let percent = |name: &str| number(name).map(|value| value * 100.0);
        // A few instrument fields are ratios in some builds and percentages in
        // others; 1.5 is far enough from 100 to tell them apart.
        let percent_auto = |name: &str| {
            number(name).map(|value| {
                if value.abs() <= 1.5 {
                    value * 100.0
                } else {
                    value
                }
            })
        };

        // `/state` names every engine; `/indicators` only describes engine 1,
        // so it is the fallback for an old recording without `/state`.
        let mut engines: Vec<EngineReadout> = state
            .as_ref()
            .map(|state| {
                state
                    .engines()
                    .into_iter()
                    .map(|engine| EngineReadout {
                        index: engine.index,
                        throttle_percent: engine.throttle_percent,
                        rpm: engine.rpm,
                        thrust_kgf: engine.thrust_kg,
                        oil_temperature_c: engine.oil_temperature_c,
                        water_temperature_c: engine.water_temperature_c,
                        head_temperature_c: engine.head_temperature_c,
                        manifold_pressure_atm: engine.manifold_atm,
                        power_hp: engine.power_hp,
                        efficiency_percent: engine.efficiency_percent,
                        propeller_pitch_deg: engine.propeller_pitch_deg,
                        mixture_percent: engine.mixture_percent,
                        supercharger_gear: engine.supercharger_gear,
                    })
                    .collect()
            })
            .unwrap_or_default();
        // `/indicators` only describes engine 1. It fills the gaps `/state`
        // leaves, and it is the sole source for a schema-1 recording.
        let instrument = EngineReadout {
            index: 1,
            throttle_percent: percent("throttle").or_else(|| number("throttle1")),
            rpm: number("rpm").or_else(|| number("rpm1")),
            thrust_kgf: number("thrust").or_else(|| number("thrust1")),
            oil_temperature_c: number("oil_temp").or_else(|| number("oil_temp1")),
            water_temperature_c: indicators
                .as_ref()
                .and_then(Indicators::coolant_temperature_c),
            head_temperature_c: indicators.as_ref().and_then(Indicators::head_temperature_c),
            manifold_pressure_atm: number("manifold_pressure")
                .or_else(|| number("manifold_pressure1")),
            power_hp: number("power").or_else(|| number("power1")),
            efficiency_percent: number("efficiency").or_else(|| number("efficiency1")),
            propeller_pitch_deg: number("pitch").or_else(|| number("pitch1")),
            mixture_percent: percent_auto("mixture").or_else(|| percent_auto("mixture1")),
            supercharger_gear: number("compressor_stage").or_else(|| number("compressor_stage1")),
        };
        if engines.is_empty() {
            let present = instrument.throttle_percent.is_some()
                || instrument.rpm.is_some()
                || instrument.thrust_kgf.is_some()
                || instrument.oil_temperature_c.is_some()
                || instrument.water_temperature_c.is_some()
                || instrument.power_hp.is_some();
            if present {
                engines.push(instrument);
            }
        }
        let first_index = engines.iter().position(|engine| engine.index == 1);
        if let Some(index) = first_index {
            let first = &mut engines[index];
            first.index = 1;
            first.throttle_percent = first.throttle_percent.or(instrument.throttle_percent);
            first.rpm = first.rpm.or(instrument.rpm);
            first.thrust_kgf = first.thrust_kgf.or(instrument.thrust_kgf);
            first.oil_temperature_c = first.oil_temperature_c.or(instrument.oil_temperature_c);
            first.manifold_pressure_atm = first
                .manifold_pressure_atm
                .or(instrument.manifold_pressure_atm);
            first.power_hp = first.power_hp.or(instrument.power_hp);
            first.efficiency_percent = first.efficiency_percent.or(instrument.efficiency_percent);
            first.propeller_pitch_deg =
                first.propeller_pitch_deg.or(instrument.propeller_pitch_deg);
            first.mixture_percent = first.mixture_percent.or(instrument.mixture_percent);
            first.supercharger_gear = first.supercharger_gear.or(instrument.supercharger_gear);
            // The instrument panel is the more precise source for engine 1:
            // `water_temperature` has tenths of a degree.
            if let Some(water) = indicators
                .as_ref()
                .and_then(Indicators::coolant_temperature_c)
            {
                first.water_temperature_c = Some(water);
            }
            if let Some(head) = indicators.as_ref().and_then(Indicators::head_temperature_c) {
                first.head_temperature_c = Some(head);
            }
        }
        let first = engines.first().copied().unwrap_or_default();

        Self {
            valid: match &state {
                Some(state) => state.valid(),
                None if state_broken => false,
                None => indicators.as_ref().is_some_and(Indicators::valid),
            },
            aircraft: indicators
                .as_ref()
                .and_then(Indicators::aircraft_type)
                .map(ToString::to_string),
            ias_mps,
            tas_mps: state.as_ref().and_then(FlightState::tas_mps),
            mach,
            altitude_m: state
                .as_ref()
                .and_then(FlightState::altitude_m)
                .or_else(|| indicators.as_ref().and_then(Indicators::altitude_m)),
            vertical_speed_mps: state
                .as_ref()
                .and_then(FlightState::vertical_speed_mps)
                .or_else(|| indicators.as_ref().and_then(Indicators::vertical_speed_mps)),
            load_factor: state.as_ref().and_then(FlightState::load_factor),
            aoa_deg: state
                .as_ref()
                .and_then(FlightState::aoa_deg)
                .or_else(|| number("aoa")),
            heading_deg: indicators.as_ref().and_then(Indicators::heading_deg),
            pitch_deg: indicators.as_ref().and_then(Indicators::pitch_deg),
            fuel_kg: indicators
                .as_ref()
                .and_then(Indicators::fuel_kg)
                .or_else(|| state.as_ref().and_then(FlightState::fuel_kg)),
            fuel_flow_kg_min: indicators.as_ref().and_then(Indicators::fuel_flow_kg_min),
            flaps_percent: state
                .as_ref()
                .and_then(FlightState::flaps_percent)
                .or_else(|| number("flaps")),
            gear_percent: state
                .as_ref()
                .and_then(FlightState::gear_percent)
                .or_else(|| percent("gears")),
            airbrake_percent: state
                .as_ref()
                .and_then(FlightState::airbrake_percent)
                .or_else(|| percent("airbrake_lever")),
            throttle_percent: first.throttle_percent,
            rpm: first.rpm,
            thrust_kgf: first.thrust_kgf,
            oil_temperature_c: first.oil_temperature_c,
            coolant_temperature_c: first.water_temperature_c,
            head_temperature_c: first.head_temperature_c,
            aos_deg: state
                .as_ref()
                .and_then(FlightState::aos_deg)
                .or_else(|| number("aos")),
            roll_angle_deg: number("aviahorizon_roll").or_else(|| number("bank")),
            roll_rate_deg_s: state
                .as_ref()
                .and_then(FlightState::roll_rate_deg_s)
                .or_else(|| number("wx")),
            radar_altitude_m: state
                .as_ref()
                .and_then(|state| state.raw().number("ralt"))
                .or_else(|| number("ralt")),
            aileron_percent: state
                .as_ref()
                .and_then(FlightState::aileron_percent)
                .or_else(|| number("aileron")),
            elevator_percent: state
                .as_ref()
                .and_then(FlightState::elevator_percent)
                .or_else(|| number("elevator")),
            rudder_percent: state
                .as_ref()
                .and_then(FlightState::rudder_percent)
                .or_else(|| number("rudder")),
            radiator_percent: percent_auto("radiator"),
            oil_radiator_percent: percent_auto("oil_radiator")
                .or_else(|| percent_auto("oil_radiator1")),
            wing_sweep_percent: percent_auto("wing_sweep"),
            wing_sweep_lever_percent: percent_auto("wing_sweep_lever"),
            nozzle_deg: number("nozzle"),
            supercharger_gear: first.supercharger_gear,
            fuel_capacity_kg: state.as_ref().and_then(FlightState::fuel_capacity_kg),
            engines,
        }
    }

    /// Indicated airspeed in km/h.
    #[must_use]
    pub fn ias_kmh(&self) -> Option<f64> {
        self.ias_mps.map(|mps| mps * 3.6)
    }

    /// True airspeed in km/h.
    #[must_use]
    pub fn tas_kmh(&self) -> Option<f64> {
        self.tas_mps.map(|mps| mps * 3.6)
    }

    /// Vertical speed in km/h, for completeness. `vertical_speed_mps` is the
    /// usual way to show a climb rate.
    #[must_use]
    pub fn vertical_speed_kmh(&self) -> Option<f64> {
        self.vertical_speed_mps.map(|mps| mps * 3.6)
    }

    /// Barometric altitude in feet, matching the game's instruments.
    #[must_use]
    pub fn altitude_ft(&self) -> Option<f64> {
        self.altitude_m.map(|metres| metres / FEET_TO_METRES)
    }

    /// One engine by 1-based index.
    ///
    /// Engine 1 falls back to the flat fields when the frame was built without
    /// an engine list, which keeps hand-written test frames working.
    #[must_use]
    pub fn engine_at(&self, index: usize) -> Option<EngineReadout> {
        if index == 0 {
            return None;
        }
        if let Some(engine) = self.engines.iter().find(|engine| engine.index == index) {
            return Some(*engine);
        }
        // Hand-built frames may omit the index; fall back to the position.
        if let Some(engine) = self.engines.get(index - 1) {
            return Some(*engine);
        }
        if index == 1 {
            return Some(EngineReadout {
                index: 1,
                throttle_percent: self.throttle_percent,
                rpm: self.rpm,
                thrust_kgf: self.thrust_kgf,
                oil_temperature_c: self.oil_temperature_c,
                water_temperature_c: self.coolant_temperature_c,
                head_temperature_c: self.head_temperature_c,
                ..EngineReadout::default()
            });
        }
        None
    }

    /// Number of engines in the frame.
    #[must_use]
    pub fn engine_count(&self) -> usize {
        self.engines.len()
    }
}

impl RawSnapshot {
    /// Reduce this frame to the HUD model. See [`Readout`].
    #[must_use]
    pub fn readout(&self) -> Readout {
        Readout::from_snapshot(self)
    }
}
