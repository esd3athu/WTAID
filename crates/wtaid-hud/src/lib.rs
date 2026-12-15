//! Indicator fields and profiles.
//!
//! A [`Profile`] is a plain JSON document: a canvas size and a list of
//! indicators, each with a field, a position and a font size. The overlay draws
//! it; the settings window edits it. Nothing here knows about windows or
//! telemetry transport, so the layout can be tested without a display.
//!
//! ```json
//! {
//!   "version": 1,
//!   "canvas": { "width": 320, "height": 320 },
//!   "indicators": [
//!     { "field": "ias_kmh", "x": 16, "y": 16, "width": 120, "size": 20 }
//!   ]
//! }
//! ```
//!
//! Missing `label`, `unit` and `decimals` fall back to the field defaults, so a
//! hand-written profile stays short and a patch that changes a default label
//! does not break old files.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use wtaid_telemetry::{Dynamics, EngineReadout, FuelStatus, Readout};

/// Schema version written into new profiles.
pub const PROFILE_VERSION: u32 = 1;

/// A number the HUD can draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    // Airspeed, altitude, navigation.
    /// Indicated airspeed in km/h.
    #[default]
    IasKmh,
    /// Indicated airspeed in m/s.
    IasMps,
    /// True airspeed in km/h.
    TasKmh,
    /// True airspeed in m/s.
    TasMps,
    /// Mach number.
    Mach,
    /// Barometric altitude in metres.
    AltitudeM,
    /// Barometric altitude in feet.
    AltitudeFt,
    /// Radar altitude in metres, when the game reports it.
    RadarAltitudeM,
    /// Vertical speed in m/s.
    VerticalSpeedMps,
    // Attitude, rotation.
    /// Load factor in g.
    LoadFactor,
    /// Angle of attack in degrees.
    AoaDeg,
    /// Angle of sideslip in degrees.
    AosDeg,
    /// Heading in degrees.
    HeadingDeg,
    /// Pitch in degrees, positive nose down.
    PitchDeg,
    /// Roll angle in degrees.
    RollAngleDeg,
    /// Roll rate in degrees per second.
    RollRateDegS,
    /// Time for a full 360° roll at the current rate, in seconds.
    RollTimeS,
    /// Turn rate in degrees per second.
    TurnRateDegS,
    /// Time for a full 360° turn, in seconds.
    TurnTimeS,
    /// Turn radius in metres.
    TurnRadiusM,
    /// Longitudinal acceleration in m/s².
    AccelerationMps2,
    // Energy.
    /// Specific energy in J/kg.
    SpecificEnergyJkg,
    /// Specific excess power in m/s.
    SepMps,
    /// Horizontal component of true airspeed in km/h.
    HorizontalSpeedKmh,
    /// Distance the aircraft would cover gliding to the ground at the current
    /// angle, in metres.
    GlideRangeM,
    // Fuel.
    /// Fuel on board in kilograms.
    FuelKg,
    /// Fuel on board as a percentage of the full tanks.
    FuelPercent,
    /// Fuel flow in kg/min.
    FuelFlowKgMin,
    /// Endurance in minutes, drawn as `m:ss`.
    EnduranceMin,
    /// Brake-specific fuel consumption, g/(hp·h).
    Bsfc,
    /// Thrust-specific fuel consumption, kg/(kgf·h).
    Tsfc,
    // Controls and configuration.
    /// Flaps in percent.
    FlapsPercent,
    /// Gear in percent.
    GearPercent,
    /// Airbrake in percent.
    AirbrakePercent,
    /// Aileron input in percent.
    AileronPercent,
    /// Elevator input in percent.
    ElevatorPercent,
    /// Rudder input in percent.
    RudderPercent,
    /// Mixture in percent.
    MixturePercent,
    /// Radiator position in percent.
    RadiatorPercent,
    /// Oil radiator position in percent.
    OilRadiatorPercent,
    /// Wing sweep in percent.
    WingSweepPercent,
    /// Wing sweep lever in percent.
    WingSweepLeverPercent,
    /// Nozzle angle in degrees (VTOL).
    NozzleDeg,
    /// Throttle in percent, `110` is afterburner.
    ThrottlePercent,
    // Engine.
    /// RPM.
    Rpm,
    /// Manifold pressure in atm.
    ManifoldPressureAtm,
    /// Supercharger gear.
    SuperchargerGear,
    /// Power in hp.
    PowerHp,
    /// Thrust in kilogram-force.
    ThrustKgf,
    /// Propeller efficiency in percent.
    PropellerEfficiencyPercent,
    /// Propeller pitch in degrees.
    PropellerPitchDeg,
    /// Oil temperature in °C.
    OilTemperatureC,
    /// Water/coolant temperature in °C.
    #[serde(alias = "coolant_temperature_c")]
    WaterTemperatureC,
    /// Cylinder-head temperature in °C.
    HeadTemperatureC,
    /// Time at full afterburner since entering the aircraft, drawn as `m:ss`.
    WepTimeS,
}

impl Field {
    /// Every field, in the order the settings window lists them.
    pub const ALL: &'static [Field] = &[
        Field::IasKmh,
        Field::IasMps,
        Field::TasKmh,
        Field::TasMps,
        Field::Mach,
        Field::AltitudeM,
        Field::AltitudeFt,
        Field::RadarAltitudeM,
        Field::VerticalSpeedMps,
        Field::LoadFactor,
        Field::AoaDeg,
        Field::AosDeg,
        Field::HeadingDeg,
        Field::PitchDeg,
        Field::RollAngleDeg,
        Field::RollRateDegS,
        Field::RollTimeS,
        Field::TurnRateDegS,
        Field::TurnTimeS,
        Field::TurnRadiusM,
        Field::AccelerationMps2,
        Field::SpecificEnergyJkg,
        Field::SepMps,
        Field::HorizontalSpeedKmh,
        Field::GlideRangeM,
        Field::FuelKg,
        Field::FuelPercent,
        Field::FuelFlowKgMin,
        Field::EnduranceMin,
        Field::Bsfc,
        Field::Tsfc,
        Field::FlapsPercent,
        Field::GearPercent,
        Field::AirbrakePercent,
        Field::AileronPercent,
        Field::ElevatorPercent,
        Field::RudderPercent,
        Field::MixturePercent,
        Field::RadiatorPercent,
        Field::OilRadiatorPercent,
        Field::WingSweepPercent,
        Field::WingSweepLeverPercent,
        Field::NozzleDeg,
        Field::ThrottlePercent,
        Field::Rpm,
        Field::ManifoldPressureAtm,
        Field::SuperchargerGear,
        Field::PowerHp,
        Field::ThrustKgf,
        Field::PropellerEfficiencyPercent,
        Field::PropellerPitchDeg,
        Field::OilTemperatureC,
        Field::WaterTemperatureC,
        Field::HeadTemperatureC,
        Field::WepTimeS,
    ];

    /// Stable variable name used in expressions and profiles.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::IasKmh => "ias_kmh",
            Self::IasMps => "ias_mps",
            Self::TasKmh => "tas_kmh",
            Self::TasMps => "tas_mps",
            Self::Mach => "mach",
            Self::AltitudeM => "altitude_m",
            Self::AltitudeFt => "altitude_ft",
            Self::RadarAltitudeM => "radar_altitude_m",
            Self::VerticalSpeedMps => "vertical_speed_mps",
            Self::LoadFactor => "load_factor",
            Self::AoaDeg => "aoa_deg",
            Self::AosDeg => "aos_deg",
            Self::HeadingDeg => "heading_deg",
            Self::PitchDeg => "pitch_deg",
            Self::RollAngleDeg => "roll_angle_deg",
            Self::RollRateDegS => "roll_rate_deg_s",
            Self::RollTimeS => "roll_time_s",
            Self::TurnRateDegS => "turn_rate_deg_s",
            Self::TurnTimeS => "turn_time_s",
            Self::TurnRadiusM => "turn_radius_m",
            Self::AccelerationMps2 => "acceleration_mps2",
            Self::SpecificEnergyJkg => "specific_energy_jkg",
            Self::SepMps => "sep_mps",
            Self::HorizontalSpeedKmh => "horizontal_speed_kmh",
            Self::GlideRangeM => "glide_range_m",
            Self::FuelKg => "fuel_kg",
            Self::FuelPercent => "fuel_percent",
            Self::FuelFlowKgMin => "fuel_flow_kg_min",
            Self::EnduranceMin => "endurance_min",
            Self::Bsfc => "bsfc",
            Self::Tsfc => "tsfc",
            Self::FlapsPercent => "flaps_percent",
            Self::GearPercent => "gear_percent",
            Self::AirbrakePercent => "airbrake_percent",
            Self::AileronPercent => "aileron_percent",
            Self::ElevatorPercent => "elevator_percent",
            Self::RudderPercent => "rudder_percent",
            Self::MixturePercent => "mixture_percent",
            Self::RadiatorPercent => "radiator_percent",
            Self::OilRadiatorPercent => "oil_radiator_percent",
            Self::WingSweepPercent => "wing_sweep_percent",
            Self::WingSweepLeverPercent => "wing_sweep_lever_percent",
            Self::NozzleDeg => "nozzle_deg",
            Self::ThrottlePercent => "throttle_percent",
            Self::Rpm => "rpm",
            Self::ManifoldPressureAtm => "manifold_pressure_atm",
            Self::SuperchargerGear => "supercharger_gear",
            Self::PowerHp => "power_hp",
            Self::ThrustKgf => "thrust_kgf",
            Self::PropellerEfficiencyPercent => "propeller_efficiency_percent",
            Self::PropellerPitchDeg => "propeller_pitch_deg",
            Self::OilTemperatureC => "oil_temperature_c",
            Self::WaterTemperatureC => "water_temperature_c",
            Self::HeadTemperatureC => "head_temperature_c",
            Self::WepTimeS => "wep_time_s",
        }
    }

    /// Whether the field describes one engine and honours `Indicator::engine`.
    #[must_use]
    pub fn is_engine(self) -> bool {
        matches!(
            self,
            Self::ThrottlePercent
                | Self::Rpm
                | Self::ManifoldPressureAtm
                | Self::SuperchargerGear
                | Self::PowerHp
                | Self::ThrustKgf
                | Self::PropellerEfficiencyPercent
                | Self::PropellerPitchDeg
                | Self::OilTemperatureC
                | Self::WaterTemperatureC
                | Self::HeadTemperatureC
                | Self::MixturePercent
        )
    }

    /// Field for a variable name, e.g. `"ias_kmh"`.
    ///
    /// `coolant_temperature_c` is accepted as an old name for
    /// `water_temperature_c`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        use std::collections::HashMap;
        use std::sync::OnceLock;

        let name = match name {
            "coolant_temperature_c" => "water_temperature_c",
            other => other,
        };
        static BY_NAME: OnceLock<HashMap<&'static str, Field>> = OnceLock::new();
        BY_NAME
            .get_or_init(|| {
                Self::ALL
                    .iter()
                    .map(|field| (field.name(), *field))
                    .collect()
            })
            .get(name)
            .copied()
    }

    /// Value of a named field, for expression lookup.
    ///
    /// Engine fields also accept a numeric suffix, e.g. `rpm_2` or
    /// `oil_temperature_c_3`.
    #[must_use]
    pub fn value_by_name(
        name: &str,
        readout: &Readout,
        fuel: &FuelStatus,
        dynamics: &Dynamics,
    ) -> Option<f64> {
        if let Some(field) = Self::from_name(name) {
            return field.value_for(readout, fuel, dynamics, 1);
        }
        let (base, suffix) = name.rsplit_once('_')?;
        let engine: u8 = suffix.parse().ok()?;
        if !(1..=MAX_ENGINES).contains(&engine) {
            return None;
        }
        let field = Self::from_name(base)?;
        field
            .is_engine()
            .then(|| field.value_for(readout, fuel, dynamics, usize::from(engine)))
            .flatten()
    }

    /// Sample value of a named field, for the settings preview.
    #[must_use]
    pub fn sample_by_name(name: &str) -> Option<f64> {
        if let Some(field) = Self::from_name(name) {
            return Some(field.sample());
        }
        let (base, suffix) = name.rsplit_once('_')?;
        let engine: u8 = suffix.parse().ok()?;
        if !(1..=MAX_ENGINES).contains(&engine) {
            return None;
        }
        let field = Self::from_name(base)?;
        field.is_engine().then(|| field.sample())
    }

    /// Default label shown in the HUD.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::IasKmh | Self::IasMps => "IAS",
            Self::TasKmh | Self::TasMps => "TAS",
            Self::Mach => "MACH",
            Self::AltitudeM | Self::AltitudeFt => "ALT",
            Self::RadarAltitudeM => "RALT",
            Self::VerticalSpeedMps => "VY",
            Self::LoadFactor => "G",
            Self::AoaDeg => "AOA",
            Self::AosDeg => "AOS",
            Self::HeadingDeg => "HDG",
            Self::PitchDeg => "PITCH",
            Self::RollAngleDeg => "ROLL",
            Self::RollRateDegS => "ROLL RATE",
            Self::RollTimeS => "ROLL T",
            Self::TurnRateDegS => "TURN RATE",
            Self::TurnTimeS => "TURN T",
            Self::TurnRadiusM => "RADIUS",
            Self::AccelerationMps2 => "ACCEL",
            Self::SpecificEnergyJkg => "ENERGY",
            Self::SepMps => "SEP",
            Self::HorizontalSpeedKmh => "HSPD",
            Self::GlideRangeM => "GLIDE",
            Self::FuelKg => "FUEL",
            Self::FuelPercent => "FUEL MAX",
            Self::FuelFlowKgMin => "FLOW",
            Self::EnduranceMin => "ENDUR",
            Self::Bsfc => "BSFC",
            Self::Tsfc => "TSFC",
            Self::FlapsPercent => "FLAPS",
            Self::GearPercent => "GEAR",
            Self::AirbrakePercent => "BRAKE",
            Self::AileronPercent => "AIL",
            Self::ElevatorPercent => "ELEV",
            Self::RudderPercent => "RUD",
            Self::MixturePercent => "MIX",
            Self::RadiatorPercent => "RAD",
            Self::OilRadiatorPercent => "OIL RAD",
            Self::WingSweepPercent => "SWEEP",
            Self::WingSweepLeverPercent => "SWEEP LVR",
            Self::NozzleDeg => "NOZZLE",
            Self::ThrottlePercent => "THR",
            Self::Rpm => "RPM",
            Self::ManifoldPressureAtm => "MANIFOLD",
            Self::SuperchargerGear => "S/C",
            Self::PowerHp => "POWER",
            Self::ThrustKgf => "THRUST",
            Self::PropellerEfficiencyPercent => "PROP EFF",
            Self::PropellerPitchDeg => "PROP PITCH",
            Self::OilTemperatureC => "OIL",
            Self::WaterTemperatureC => "WATER",
            Self::HeadTemperatureC => "HEAD",
            Self::WepTimeS => "WEP",
        }
    }

    /// Default unit shown after the value. Empty means no unit.
    #[must_use]
    pub fn unit(self) -> &'static str {
        match self {
            Self::IasKmh | Self::TasKmh | Self::HorizontalSpeedKmh => "km/h",
            Self::IasMps | Self::TasMps | Self::VerticalSpeedMps | Self::SepMps => "m/s",
            Self::Mach | Self::SuperchargerGear | Self::Rpm | Self::WepTimeS => "",
            Self::AltitudeM | Self::RadarAltitudeM | Self::TurnRadiusM | Self::GlideRangeM => "m",
            Self::AltitudeFt => "ft",
            Self::LoadFactor => "g",
            Self::AoaDeg
            | Self::AosDeg
            | Self::HeadingDeg
            | Self::PitchDeg
            | Self::RollAngleDeg
            | Self::NozzleDeg
            | Self::PropellerPitchDeg => "°",
            Self::RollRateDegS | Self::TurnRateDegS => "°/s",
            Self::RollTimeS | Self::TurnTimeS => "s",
            Self::AccelerationMps2 => "m/s²",
            Self::SpecificEnergyJkg => "J/kg",
            Self::FuelKg => "kg",
            Self::FuelPercent
            | Self::FlapsPercent
            | Self::GearPercent
            | Self::AirbrakePercent
            | Self::AileronPercent
            | Self::ElevatorPercent
            | Self::RudderPercent
            | Self::MixturePercent
            | Self::RadiatorPercent
            | Self::OilRadiatorPercent
            | Self::WingSweepPercent
            | Self::WingSweepLeverPercent
            | Self::ThrottlePercent
            | Self::PropellerEfficiencyPercent => "%",
            Self::FuelFlowKgMin => "kg/min",
            Self::EnduranceMin => "",
            Self::Bsfc => "g/hp/h",
            Self::Tsfc => "kg/kgf/h",
            Self::ManifoldPressureAtm => "atm",
            Self::PowerHp => "hp",
            Self::ThrustKgf => "kgf",
            Self::OilTemperatureC | Self::WaterTemperatureC | Self::HeadTemperatureC => "°C",
        }
    }

    /// Default number of decimals.
    #[must_use]
    pub fn decimals(self) -> u8 {
        match self {
            Self::IasMps
            | Self::TasMps
            | Self::VerticalSpeedMps
            | Self::AoaDeg
            | Self::AosDeg
            | Self::SepMps
            | Self::AccelerationMps2
            | Self::PitchDeg
            | Self::RollRateDegS
            | Self::RollTimeS
            | Self::TurnRateDegS
            | Self::TurnTimeS
            | Self::FuelFlowKgMin
            | Self::PropellerPitchDeg
            | Self::OilTemperatureC
            | Self::WaterTemperatureC
            | Self::HeadTemperatureC => 1,
            Self::Mach | Self::LoadFactor | Self::ManifoldPressureAtm | Self::Tsfc => 2,
            _ => 0,
        }
    }

    /// A plausible value for the settings preview.
    #[must_use]
    pub fn sample(self) -> f64 {
        match self {
            Self::IasKmh => 845.0,
            Self::IasMps => 235.0,
            Self::TasKmh => 900.0,
            Self::TasMps => 250.0,
            Self::Mach => 0.95,
            Self::AltitudeM => 3000.0,
            Self::AltitudeFt => 10_000.0,
            Self::RadarAltitudeM => 1_500.0,
            Self::VerticalSpeedMps => 12.5,
            Self::LoadFactor => 1.0,
            Self::AoaDeg => 4.5,
            Self::AosDeg => 1.2,
            Self::HeadingDeg => 90.0,
            Self::PitchDeg => 5.0,
            Self::RollAngleDeg => 30.0,
            Self::RollRateDegS => 60.0,
            Self::RollTimeS => 6.0,
            Self::TurnRateDegS => 15.0,
            Self::TurnTimeS => 24.0,
            Self::TurnRadiusM => 800.0,
            Self::AccelerationMps2 => 3.5,
            Self::SpecificEnergyJkg => 30_000.0,
            Self::SepMps => 40.0,
            Self::HorizontalSpeedKmh => 800.0,
            Self::GlideRangeM => 12_000.0,
            Self::FuelKg => 1752.0,
            Self::FuelPercent => 60.0,
            Self::FuelFlowKgMin => 367.5,
            Self::EnduranceMin => 4.77,
            Self::Bsfc => 280.0,
            Self::Tsfc => 0.8,
            Self::FlapsPercent => 20.0,
            Self::GearPercent => 80.0,
            Self::AirbrakePercent => 25.0,
            Self::AileronPercent => 10.0,
            Self::ElevatorPercent => -5.0,
            Self::RudderPercent => 3.0,
            Self::MixturePercent => 80.0,
            Self::RadiatorPercent => 50.0,
            Self::OilRadiatorPercent => 50.0,
            Self::WingSweepPercent => 40.0,
            Self::WingSweepLeverPercent => 40.0,
            Self::NozzleDeg => 10.0,
            Self::ThrottlePercent => 110.0,
            Self::Rpm => 13_100.0,
            Self::ManifoldPressureAtm => 1.2,
            Self::SuperchargerGear => 2.0,
            Self::PowerHp => 1_200.0,
            Self::ThrustKgf => 10_836.0,
            Self::PropellerEfficiencyPercent => 80.0,
            Self::PropellerPitchDeg => 25.0,
            Self::OilTemperatureC => 94.0,
            Self::WaterTemperatureC => 95.4,
            Self::HeadTemperatureC => 200.0,
            Self::WepTimeS => 45.0,
        }
    }

    /// Read the value from a HUD frame for engine 1 and no dynamics.
    ///
    /// Use [`Field::value_for`] when the indicator has an engine or when
    /// acceleration, SEP and WEP time are involved.
    #[must_use]
    pub fn value(self, readout: &Readout, fuel: &FuelStatus) -> Option<f64> {
        self.value_for(readout, fuel, &Dynamics::default(), 1)
    }

    /// Read the value for one engine. `engine` is 1-based and only used by
    /// [`Field::is_engine`] fields.
    #[must_use]
    pub fn value_for(
        self,
        readout: &Readout,
        fuel: &FuelStatus,
        dynamics: &Dynamics,
        engine: usize,
    ) -> Option<f64> {
        if self.is_engine() {
            return readout
                .engine_at(engine)
                .and_then(|data| self.engine_value(&data));
        }
        match self {
            Self::IasKmh => readout.ias_kmh(),
            Self::IasMps => readout.ias_mps,
            Self::TasKmh => readout.tas_kmh(),
            Self::TasMps => readout.tas_mps,
            Self::Mach => readout.mach,
            Self::AltitudeM => readout.altitude_m,
            Self::AltitudeFt => readout.altitude_ft(),
            Self::RadarAltitudeM => readout.radar_altitude_m,
            Self::VerticalSpeedMps => readout.vertical_speed_mps,
            Self::LoadFactor => readout.load_factor,
            Self::AoaDeg => readout.aoa_deg,
            Self::AosDeg => readout.aos_deg,
            Self::HeadingDeg => readout.heading_deg,
            Self::PitchDeg => readout.pitch_deg,
            Self::RollAngleDeg => readout.roll_angle_deg,
            Self::RollRateDegS => readout.roll_rate_deg_s,
            Self::RollTimeS => readout
                .roll_rate_deg_s
                .filter(|rate| rate.abs() > 0.1)
                .map(|rate| 360.0 / rate.abs()),
            Self::TurnRateDegS => turn_rate_deg_s(readout),
            Self::TurnTimeS => turn_rate_deg_s(readout)
                .filter(|rate| *rate > 0.1)
                .map(|rate| 360.0 / rate),
            Self::TurnRadiusM => turn_radius_m(readout),
            Self::AccelerationMps2 => dynamics.acceleration_mps2,
            Self::SpecificEnergyJkg => specific_energy(readout),
            Self::SepMps => dynamics.sep_mps,
            Self::HorizontalSpeedKmh => horizontal_speed_mps(readout).map(|speed| speed * 3.6),
            Self::GlideRangeM => glide_range_m(readout),
            Self::FuelKg => readout.fuel_kg,
            Self::FuelPercent => match (readout.fuel_kg, readout.fuel_capacity_kg) {
                (Some(fuel), Some(capacity)) if capacity > 0.0 => Some(fuel / capacity * 100.0),
                _ => None,
            },
            Self::FuelFlowKgMin => readout.fuel_flow_kg_min,
            Self::EnduranceMin => fuel.endurance_min,
            // Fuel flow is reported for the aircraft, so specific consumption
            // uses the first engine's power or thrust.
            Self::Bsfc => match (readout.fuel_flow_kg_min, readout.engine_at(1)) {
                (Some(flow), Some(data)) => data
                    .power_hp
                    .filter(|power| *power > 0.0)
                    .map(|power| flow * 60_000.0 / power),
                _ => None,
            },
            Self::Tsfc => match (readout.fuel_flow_kg_min, readout.engine_at(1)) {
                (Some(flow), Some(data)) => data
                    .thrust_kgf
                    .filter(|thrust| *thrust > 0.0)
                    .map(|thrust| flow * 60.0 / thrust),
                _ => None,
            },
            Self::FlapsPercent => readout.flaps_percent,
            Self::GearPercent => readout.gear_percent,
            Self::AirbrakePercent => readout.airbrake_percent,
            Self::AileronPercent => readout.aileron_percent,
            Self::ElevatorPercent => readout.elevator_percent,
            Self::RudderPercent => readout.rudder_percent,
            Self::RadiatorPercent => readout.radiator_percent,
            Self::OilRadiatorPercent => readout.oil_radiator_percent,
            Self::WingSweepPercent => readout.wing_sweep_percent,
            Self::WingSweepLeverPercent => readout.wing_sweep_lever_percent,
            Self::NozzleDeg => readout.nozzle_deg,
            Self::WepTimeS => Some(dynamics.wep_seconds),
            // Engine fields were handled above; listing them keeps the match
            // exhaustive when a new field is added.
            Self::ThrottlePercent
            | Self::Rpm
            | Self::ManifoldPressureAtm
            | Self::SuperchargerGear
            | Self::PowerHp
            | Self::ThrustKgf
            | Self::PropellerEfficiencyPercent
            | Self::PropellerPitchDeg
            | Self::OilTemperatureC
            | Self::WaterTemperatureC
            | Self::HeadTemperatureC
            | Self::MixturePercent => None,
        }
    }

    /// Value from one engine record.
    fn engine_value(self, engine: &EngineReadout) -> Option<f64> {
        match self {
            Self::ThrottlePercent => engine.throttle_percent,
            Self::Rpm => engine.rpm,
            Self::ManifoldPressureAtm => engine.manifold_pressure_atm,
            Self::SuperchargerGear => engine.supercharger_gear,
            Self::PowerHp => engine.power_hp,
            Self::ThrustKgf => engine.thrust_kgf,
            Self::PropellerEfficiencyPercent => engine.efficiency_percent,
            Self::PropellerPitchDeg => engine.propeller_pitch_deg,
            Self::OilTemperatureC => engine.oil_temperature_c,
            Self::WaterTemperatureC => engine.water_temperature_c,
            Self::HeadTemperatureC => engine.head_temperature_c,
            Self::MixturePercent => engine.mixture_percent,
            _ => None,
        }
    }

    /// Format a value for the HUD. Durations are drawn as `m:ss`.
    #[must_use]
    pub fn format(self, value: f64, decimals: u8) -> String {
        if !value.is_finite() {
            return "—".to_string();
        }
        // Endurance is stored in minutes, WEP time in seconds; both are drawn
        // as `m:ss` (or `h:mm:ss` past an hour).
        let duration_seconds = match self {
            Self::EnduranceMin => Some(value * 60.0),
            Self::WepTimeS => Some(value),
            _ => None,
        };
        if let Some(seconds) = duration_seconds {
            let total = seconds.round().max(0.0) as u64;
            let hours = total / 3600;
            let minutes = (total / 60) % 60;
            let seconds = total % 60;
            return if hours > 0 {
                format!("{hours}:{minutes:02}:{seconds:02}")
            } else {
                format!("{minutes}:{seconds:02}")
            };
        }
        format!("{value:.decimals$}", decimals = decimals as usize)
    }
}

/// Standard gravity, m/s².
const GRAVITY: f64 = 9.806_65;

/// Horizontal component of true airspeed, m/s.
fn horizontal_speed_mps(readout: &Readout) -> Option<f64> {
    let tas = readout.tas_mps?;
    let vertical = readout.vertical_speed_mps?;
    Some((tas * tas - vertical * vertical).max(0.0).sqrt())
}

/// Turn rate in degrees per second from load factor and true airspeed.
fn turn_rate_deg_s(readout: &Readout) -> Option<f64> {
    let tas = readout.tas_mps.filter(|speed| *speed > 0.5)?;
    let load = readout.load_factor?;
    let lateral = (load * load - 1.0).max(0.0).sqrt();
    Some((GRAVITY * lateral / tas).to_degrees())
}

/// Turn radius in metres.
fn turn_radius_m(readout: &Readout) -> Option<f64> {
    let tas = readout.tas_mps.filter(|speed| *speed > 0.5)?;
    let load = readout.load_factor?;
    let lateral = (load * load - 1.0).max(0.0).sqrt();
    (lateral > 1e-3).then(|| tas * tas / (GRAVITY * lateral))
}

/// Specific energy in J/kg.
fn specific_energy(readout: &Readout) -> Option<f64> {
    let altitude = readout.altitude_m?;
    let tas = readout.tas_mps?;
    Some(GRAVITY * altitude + tas * tas / 2.0)
}

/// Distance covered gliding to the ground, metres.
fn glide_range_m(readout: &Readout) -> Option<f64> {
    let altitude = readout.altitude_m?;
    let vertical = readout.vertical_speed_mps?;
    let horizontal = horizontal_speed_mps(readout)?;
    if vertical >= -0.1 {
        return None;
    }
    Some(altitude * horizontal / vertical.abs())
}

/// One drawn indicator: what, where, and how big.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Indicator {
    #[serde(default)]
    pub field: Field,
    /// 1-based engine for [`Field::is_engine`] fields; ignored by the others.
    #[serde(default = "default_engine", skip_serializing_if = "is_default_engine")]
    pub engine: u8,
    /// Override the field's default label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Override the field's default unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Override the field's default decimals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    /// Left edge inside the canvas, in points.
    #[serde(default = "default_x")]
    pub x: f32,
    /// Top edge inside the canvas, in points.
    #[serde(default = "default_y")]
    pub y: f32,
    /// Width of the value column, in points.
    #[serde(default = "default_width")]
    pub width: f32,
    /// Font size of the value, in points.
    #[serde(default = "default_size")]
    pub size: f32,
    /// Formula that replaces the field's value, e.g. `(tas_kmh - ias_kmh) / 3.6`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// Optional formula that must be true for the indicator to be drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_if: Option<String>,
    /// Threshold mode for visibility: compare this indicator's own value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_if_condition: Option<Condition>,
    /// Threshold for [`Indicator::show_if_condition`].
    #[serde(default)]
    pub show_if_value: f64,
    /// Default value colour as `#rrggbb`. `None` uses the overlay's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Colour rules; the first match wins. Empty keeps [`Indicator::color`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
    /// Exponential smoothing time constant in milliseconds. `None` or `0`
    /// draws the raw value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoothing_ms: Option<u32>,
}

impl Default for Indicator {
    fn default() -> Self {
        Self {
            field: Field::default(),
            engine: default_engine(),
            label: None,
            unit: None,
            decimals: None,
            x: default_x(),
            y: default_y(),
            width: default_width(),
            size: default_size(),
            expression: None,
            show_if: None,
            show_if_condition: None,
            show_if_value: 0.0,
            color: None,
            rules: Vec::new(),
            smoothing_ms: None,
        }
    }
}

/// Highest engine index an indicator may select.
pub const MAX_ENGINES: u8 = 8;

fn default_engine() -> u8 {
    1
}

fn is_default_engine(engine: &u8) -> bool {
    *engine == 1
}

impl Indicator {
    /// A new indicator of `field`, with default label, unit and precision.
    #[must_use]
    pub fn new(field: Field, x: f32, y: f32) -> Self {
        Self {
            field,
            x,
            y,
            ..Self::default()
        }
    }

    /// Label to draw: the override, the field default, or empty for a formula.
    ///
    /// Engine fields numbered above 1 get the engine appended (`RPM 2`) unless
    /// the profile sets a custom label.
    #[must_use]
    pub fn label(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        if self.expression.is_some() {
            return String::new();
        }
        let base = self.field.label();
        if self.field.is_engine() && self.engine > 1 {
            format!("{base} {}", self.engine)
        } else {
            base.to_string()
        }
    }

    /// Unit to draw: the override, the field default, or empty for a formula.
    #[must_use]
    pub fn unit(&self) -> &str {
        self.unit.as_deref().unwrap_or_else(|| {
            if self.expression.is_some() {
                ""
            } else {
                self.field.unit()
            }
        })
    }

    /// Decimals to use: the override, the field default, or one for a formula.
    #[must_use]
    pub fn decimals(&self) -> u8 {
        self.decimals.unwrap_or_else(|| {
            if self.expression.is_some() {
                1
            } else {
                self.field.decimals()
            }
        })
    }

    /// Height of the clickable block used by the settings preview.
    #[must_use]
    pub fn block_height(&self) -> f32 {
        self.size * 1.4
    }

    /// Format a value for drawing. Formulas use plain decimals; fields keep
    /// their own formatter (endurance as `m:ss`).
    #[must_use]
    pub fn format(&self, value: f64) -> String {
        if self.expression.is_some() {
            if value.is_finite() {
                format!("{value:.decimals$}", decimals = self.decimals() as usize)
            } else {
                "—".to_string()
            }
        } else {
            self.field.format(value, self.decimals())
        }
    }

    /// Smoothing time constant in seconds, when enabled.
    #[must_use]
    pub fn smoothing_seconds(&self) -> Option<f64> {
        self.smoothing_ms
            .filter(|milliseconds| *milliseconds > 0)
            .map(|milliseconds| f64::from(milliseconds) / 1000.0)
    }

    /// Colour for a value: the first matching rule, then the default colour.
    ///
    /// Expression rules are ignored here; use [`Indicator::value_color_with`]
    /// when `when` sources can be evaluated.
    #[must_use]
    pub fn value_color(&self, value: Option<f64>) -> Option<&str> {
        self.value_color_with(value, |_| None)
    }

    /// Colour for a value, evaluating expression rules through `when`.
    #[must_use]
    pub fn value_color_with(
        &self,
        value: Option<f64>,
        mut when: impl FnMut(&str) -> Option<bool>,
    ) -> Option<&str> {
        for rule in &self.rules {
            if rule.matches(value, &mut when) {
                return Some(&rule.color);
            }
        }
        self.color.as_deref()
    }
}

/// When a colour rule applies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// The value is strictly greater than the threshold.
    #[default]
    Above,
    /// The value is strictly less than the threshold.
    Below,
}

impl Condition {
    /// Whether `value` satisfies this condition at `threshold`.
    #[must_use]
    pub fn matches(self, value: f64, threshold: f64) -> bool {
        match self {
            Self::Above => value > threshold,
            Self::Below => value < threshold,
        }
    }
}

/// One colour threshold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// Direction of the comparison, used when `when` is absent.
    #[serde(default = "default_condition")]
    pub condition: Condition,
    /// Threshold in the field's own unit, used when `when` is absent.
    #[serde(default)]
    pub value: f64,
    /// Formula that decides the match. Overrides `condition`/`value`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Colour as `#rrggbb` when the rule matches.
    pub color: String,
}

impl Rule {
    /// A new rule.
    #[must_use]
    pub fn new(condition: Condition, value: f64, color: impl Into<String>) -> Self {
        Self {
            condition,
            value,
            when: None,
            color: color.into(),
        }
    }

    /// A rule driven by an expression instead of a single threshold.
    #[must_use]
    pub fn when(source: impl Into<String>, color: impl Into<String>) -> Self {
        Self {
            condition: Condition::Above,
            value: 0.0,
            when: Some(source.into()),
            color: color.into(),
        }
    }

    /// Whether this rule matches `value`; multi-field rules use `when`.
    #[must_use]
    pub fn matches(&self, value: Option<f64>, when: impl FnOnce(&str) -> Option<bool>) -> bool {
        match &self.when {
            Some(source) => when(source).unwrap_or(false),
            None => value.is_some_and(|value| self.condition.matches(value, self.value)),
        }
    }
}

fn default_condition() -> Condition {
    Condition::Above
}

/// Parse `#rrggbb` or `rrggbb` into bytes.
#[must_use]
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let red = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let green = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let blue = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([red, green, blue])
}

/// Format bytes as `#rrggbb`.
#[must_use]
pub fn format_color([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// Canvas dimensions in points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Canvas {
    #[serde(default = "default_canvas_width")]
    pub width: f32,
    #[serde(default = "default_canvas_height")]
    pub height: f32,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            width: default_canvas_width(),
            height: default_canvas_height(),
        }
    }
}

impl Canvas {
    /// How much a profile canvas should be scaled to cover `monitor` (both in
    /// logical points) when the profile was made for a different resolution.
    ///
    /// High-DPI screens already keep the same logical size (4K at 200% looks
    /// like 1920×1080 points), so this only changes anything when the logical
    /// resolution differs: 2K at 100%, 4K at 150%, a moved profile, etc.
    /// Profiles with a very different aspect ratio or a small custom panel
    /// (for example 320×320) are left alone at 1.0.
    #[must_use]
    pub fn fit_factor(self, monitor: Self) -> f32 {
        if self.width <= 0.0
            || self.height <= 0.0
            || !self.width.is_finite()
            || !self.height.is_finite()
            || monitor.width <= 0.0
            || monitor.height <= 0.0
            || !monitor.width.is_finite()
            || !monitor.height.is_finite()
        {
            return 1.0;
        }
        let ratio_x = monitor.width / self.width;
        let ratio_y = monitor.height / self.height;
        if !(0.5..=3.0).contains(&ratio_x) || !(0.5..=3.0).contains(&ratio_y) {
            return 1.0;
        }
        let aspect = ratio_x / ratio_y;
        if !(0.8..=1.25).contains(&aspect) {
            return 1.0;
        }
        ratio_x.min(ratio_y)
    }

    /// The primary monitor's logical size, used when a profile is first
    /// created so the HUD starts covering the screen. Falls back to 1920×1080
    /// where monitor enumeration is not available yet.
    #[must_use]
    pub fn primary_monitor() -> Self {
        #[cfg(windows)]
        {
            if let Ok(displays) = display_info::DisplayInfo::all() {
                if let Some(display) = displays
                    .iter()
                    .find(|display| display.is_primary)
                    .or_else(|| displays.first())
                {
                    let scale = display.scale_factor.max(0.1);
                    return Self {
                        width: (display.width as f32 / scale).clamp(100.0, 8192.0),
                        height: (display.height as f32 / scale).clamp(100.0, 8192.0),
                    };
                }
            }
        }
        Self {
            width: 1920.0,
            height: 1080.0,
        }
    }
}

/// A text value read from the screen and drawn by the overlay.
///
/// The overlay finds `anchor` (a calibrated label, see `wtaid-glyphs`) inside
/// `search`, reads the digits next to it with the local neural model and draws
/// `prefix + value + suffix` at `x`, `y`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextItem {
    /// Stable name for this item, shown in the settings window.
    pub name: String,
    /// Label anchor name, a file in the glyphs directory.
    pub anchor: String,
    /// Search area in window pixels: `[x, y, width, height]`.
    pub search: [u32; 4],
    /// Game window width in pixels when `search` and the anchor were
    /// calibrated. Used to scale them on 2K/4K resolutions.
    #[serde(default = "default_reference_width")]
    pub reference_width: u32,
    /// Game window height in pixels when `search` and the anchor were
    /// calibrated.
    #[serde(default = "default_reference_height")]
    pub reference_height: u32,
    /// Upscale factor before OCR; HUD glyphs are about 14 px tall.
    pub scale: u32,
    /// Position on the profile canvas.
    pub x: f32,
    /// Position on the profile canvas.
    pub y: f32,
    /// Font size in points.
    pub size: f32,
    /// Drawn before the value, e.g. `ЛТЦ `.
    pub prefix: String,
    /// Drawn after the value.
    pub suffix: String,
    /// Disable without deleting.
    pub visible: bool,
}

impl Default for TextItem {
    fn default() -> Self {
        Self {
            name: "text".to_string(),
            anchor: "text".to_string(),
            search: [0, 0, 240, 80],
            reference_width: default_reference_width(),
            reference_height: default_reference_height(),
            scale: 2,
            x: 24.0,
            y: 24.0,
            size: 20.0,
            prefix: String::new(),
            suffix: String::new(),
            visible: true,
        }
    }
}

impl TextItem {
    /// Scale from the calibration resolution to the current game window.
    /// 16:9 2K/4K resolutions change both axes by the same factor; HUD rows
    /// follow the window height.
    #[must_use]
    pub fn resolution_scale(&self, window_height: u32) -> f32 {
        let reference = self.reference_height.max(16) as f32;
        let scale = window_height as f32 / reference;
        if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.25, 4.0)
        } else {
            1.0
        }
    }

    /// Search rectangle in current game-window pixels. At the calibration
    /// resolution this is exactly `search`.
    #[must_use]
    pub fn scaled_search(&self, window_width: u32, window_height: u32) -> Option<[u32; 4]> {
        if window_width == 0 || window_height == 0 {
            return None;
        }
        let scale = self.resolution_scale(window_height);
        let x = (self.search[0] as f32 * scale).round().max(0.0) as u32;
        let y = (self.search[1] as f32 * scale).round().max(0.0) as u32;
        if x >= window_width || y >= window_height {
            return None;
        }
        let width = ((self.search[2] as f32 * scale).round() as u32)
            .max(1)
            .min(window_width - x);
        let height = ((self.search[3] as f32 * scale).round() as u32)
            .max(1)
            .min(window_height - y);
        Some([x, y, width, height])
    }

    /// Neural upscale factor for the current resolution: a 14 px HUD glyph
    /// needs 2× at 1080p, while a 28 px glyph at 4K reads best at 1×.
    #[must_use]
    pub fn ocr_scale_at(&self, resolution_scale: f32) -> u32 {
        let scale = self.scale as f32 / resolution_scale.max(0.25);
        (scale.round() as i32).clamp(1, 4) as u32
    }

    /// Clamp a hand-edited item to sane values.
    pub fn sanitise(&mut self) {
        self.name = self.name.trim().chars().take(32).collect();
        if self.name.is_empty() {
            self.name = "text".to_string();
        }
        self.anchor = self.anchor.trim().chars().take(64).collect();
        if self.anchor.is_empty() {
            self.anchor = self.name.clone();
        }
        self.search[2] = self.search[2].clamp(8, 4096);
        self.search[3] = self.search[3].clamp(8, 4096);
        if !(16..=32768).contains(&self.reference_width) {
            self.reference_width = default_reference_width();
        }
        if !(16..=32768).contains(&self.reference_height) {
            self.reference_height = default_reference_height();
        }
        self.scale = self.scale.clamp(1, 4);
        // Whole points: fractional coordinates put the same glyph at a
        // different subpixel phase, which changes how heavy it looks.
        self.x = sane(self.x, -8192.0, 8192.0, 24.0).round();
        self.y = sane(self.y, -8192.0, 8192.0, 24.0).round();
        self.size = sane(self.size, 8.0, 120.0, 20.0);
        self.prefix = self.prefix.chars().take(32).collect();
        self.suffix = self.suffix.chars().take(32).collect();
    }
}

/// A complete HUD layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// Schema version.
    #[serde(default = "default_version")]
    pub version: u32,
    /// Canvas size in points.
    #[serde(default)]
    pub canvas: Canvas,
    /// Indicators in drawing order.
    #[serde(default = "default_indicators")]
    pub indicators: Vec<Indicator>,
    /// Optional sound alerts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alerts: Vec<Alert>,
    /// Text values read from the screen and drawn like indicators.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<TextItem>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            version: PROFILE_VERSION,
            canvas: Canvas::default(),
            indicators: default_indicators(),
            alerts: Vec::new(),
            texts: Vec::new(),
        }
    }
}

/// One sound alert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    /// Expression that triggers the sound when true. Ignored when
    /// [`Alert::indicator`] is set.
    #[serde(default)]
    pub when: String,
    /// Indicator on the canvas whose value is compared with [`Alert::value`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indicator: Option<usize>,
    /// Comparison used with [`Alert::indicator`].
    #[serde(default)]
    pub condition: Condition,
    /// Threshold in the indicator's own unit.
    #[serde(default)]
    pub value: f64,
    /// Optional audio file, relative to the config directory or absolute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Built-in tone frequency when `file` is absent.
    #[serde(default = "default_tone")]
    pub tone_hz: f32,
    /// Built-in tone duration when `file` is absent.
    #[serde(default = "default_alert_duration")]
    pub duration_ms: u32,
    /// Playback volume, `0..=1`.
    #[serde(default = "default_volume")]
    pub volume: f32,
    /// Repeat while the condition stays true, in milliseconds. `None` means
    /// only on the rising edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_ms: Option<u32>,
    /// Disable without deleting.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Play continuously while the condition stays true.
    #[serde(default)]
    pub looped: bool,
}

impl Default for Alert {
    fn default() -> Self {
        Self {
            when: String::new(),
            indicator: None,
            condition: Condition::Above,
            value: 0.0,
            file: None,
            tone_hz: default_tone(),
            duration_ms: default_alert_duration(),
            volume: default_volume(),
            repeat_ms: None,
            enabled: true,
            looped: false,
        }
    }
}

impl Alert {
    /// A new alert with the default tone, triggered by a formula.
    #[must_use]
    pub fn new(when: impl Into<String>) -> Self {
        Self {
            when: when.into(),
            ..Self::default()
        }
    }

    /// A new alert that compares one indicator on the canvas with a threshold.
    #[must_use]
    pub fn threshold(indicator: usize, value: f64) -> Self {
        Self {
            indicator: Some(indicator),
            value,
            ..Self::default()
        }
    }
}

fn default_tone() -> f32 {
    880.0
}

fn default_alert_duration() -> u32 {
    200
}

fn default_volume() -> f32 {
    0.6
}

fn default_true() -> bool {
    true
}

fn default_x() -> f32 {
    16.0
}

fn default_y() -> f32 {
    16.0
}

fn default_width() -> f32 {
    160.0
}

fn default_size() -> f32 {
    20.0
}

fn default_version() -> u32 {
    PROFILE_VERSION
}

fn default_reference_width() -> u32 {
    1920
}

fn default_reference_height() -> u32 {
    1080
}

fn default_canvas_width() -> f32 {
    320.0
}

fn default_canvas_height() -> f32 {
    320.0
}

fn default_indicators() -> Vec<Indicator> {
    const FIELDS: [Field; 7] = [
        Field::IasKmh,
        Field::AltitudeM,
        Field::FuelKg,
        Field::EnduranceMin,
        Field::FlapsPercent,
        Field::GearPercent,
        Field::AirbrakePercent,
    ];
    FIELDS
        .iter()
        .enumerate()
        .map(|(index, field)| Indicator::new(*field, 16.0, 16.0 + index as f32 * 40.0))
        .collect()
}

impl Profile {
    /// Scale every canvas-space coordinate and font size proportionally when
    /// the profile is fitted to another resolution (for example 1920×1080 →
    /// 2560×1440 or 3840×2160). OCR search rectangles stay in game-window
    /// pixels because they are calibrated separately for the game resolution.
    pub fn rescale_canvas(&mut self, target: Canvas) {
        let old_width = self.canvas.width.max(1.0);
        let old_height = self.canvas.height.max(1.0);
        let scale_x = target.width / old_width;
        let scale_y = target.height / old_height;
        if !scale_x.is_finite() || !scale_y.is_finite() || scale_x <= 0.0 || scale_y <= 0.0 {
            return;
        }
        for indicator in &mut self.indicators {
            indicator.x = (indicator.x * scale_x).round();
            indicator.y = (indicator.y * scale_y).round();
            indicator.width *= scale_x;
            indicator.size *= scale_y;
        }
        for text in &mut self.texts {
            text.x = (text.x * scale_x).round();
            text.y = (text.y * scale_y).round();
            text.size *= scale_y;
        }
        self.canvas = target;
        self.sanitise();
    }

    /// Read a profile.
    ///
    /// # Errors
    ///
    /// Propagates I/O and JSON errors.
    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        let text = fs::read_to_string(path)?;
        let mut profile: Self = serde_json::from_str(&text)?;
        profile.sanitise();
        Ok(profile)
    }

    /// Read a profile, falling back to the default with a warning.
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        match Self::load(path) {
            Ok(profile) => profile,
            Err(ProfileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Self::default()
            }
            Err(error) => {
                eprintln!(
                    "wtaid: cannot read profile {} ({error}), using the default",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Write the profile, replacing the file as atomically as the platform
    /// allows.
    ///
    /// # Errors
    ///
    /// Propagates I/O and JSON errors.
    pub fn save(&self, path: &Path) -> Result<(), ProfileError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, text)?;
        if fs::rename(&temporary, path).is_err() {
            let _ = fs::remove_file(path);
            fs::rename(&temporary, path)?;
        }
        Ok(())
    }

    /// Clamp hand-edited values to something the renderer can handle.
    pub fn sanitise(&mut self) {
        self.version = PROFILE_VERSION;
        self.canvas.width = sane(self.canvas.width, 100.0, 8192.0, 320.0);
        self.canvas.height = sane(self.canvas.height, 100.0, 8192.0, 320.0);
        self.alerts.truncate(32);
        for alert in &mut self.alerts {
            alert.when = alert.when.trim().chars().take(512).collect();
            alert.file = alert
                .file
                .take()
                .map(|file| file.trim().chars().take(512).collect::<String>())
                .filter(|file| !file.is_empty());
            alert.tone_hz = sane(alert.tone_hz, 80.0, 4000.0, 880.0);
            alert.duration_ms = alert.duration_ms.clamp(20, 2000);
            alert.volume = if alert.volume.is_finite() {
                alert.volume.clamp(0.0, 1.0)
            } else {
                0.6
            };
            if let Some(index) = alert.indicator {
                if index >= self.indicators.len().min(64) {
                    alert.indicator = None;
                } else {
                    // A threshold alert uses its indicator, not a formula.
                    alert.when.clear();
                }
            }
            if !alert.value.is_finite() {
                alert.value = 0.0;
            }
            if let Some(repeat) = alert.repeat_ms {
                alert.repeat_ms = if repeat == 0 {
                    None
                } else {
                    Some(repeat.clamp(50, 60_000))
                };
            }
        }
        self.alerts
            .retain(|alert| !alert.when.is_empty() || alert.indicator.is_some());

        self.texts.truncate(16);
        for text in &mut self.texts {
            text.sanitise();
        }

        self.indicators.truncate(64);
        for indicator in &mut self.indicators {
            indicator.engine = indicator.engine.clamp(1, MAX_ENGINES);
            indicator.x = sane(indicator.x, 0.0, self.canvas.width - 8.0, 16.0).round();
            indicator.y = sane(indicator.y, 0.0, self.canvas.height - 8.0, 16.0).round();
            indicator.width = sane(indicator.width, 20.0, 1000.0, 120.0);
            indicator.size = sane(indicator.size, 8.0, 96.0, 20.0);
            if let Some(decimals) = indicator.decimals {
                indicator.decimals = Some(decimals.min(4));
            }
            indicator.rules.truncate(16);
            indicator
                .rules
                .retain(|rule| rule.value.is_finite() && parse_color(&rule.color).is_some());
            for rule in &mut indicator.rules {
                rule.when = sanitise_source(rule.when.take());
            }
            indicator.expression = sanitise_source(indicator.expression.take());
            indicator.show_if = sanitise_source(indicator.show_if.take());
            if indicator.show_if_condition.is_some() {
                indicator.show_if = None;
            }
            if !indicator.show_if_value.is_finite() {
                indicator.show_if_value = 0.0;
            }
            if indicator
                .color
                .as_deref()
                .is_some_and(|color| parse_color(color).is_none())
            {
                indicator.color = None;
            }
            if let Some(smoothing) = indicator.smoothing_ms {
                indicator.smoothing_ms = if smoothing == 0 {
                    None
                } else {
                    Some(smoothing.min(5000))
                };
            }
        }
    }

    /// Dimensions of the profile canvas in points.
    #[must_use]
    pub fn canvas_size(&self) -> (f32, f32) {
        (self.canvas.width, self.canvas.height)
    }
}

fn sanitise_source(source: Option<String>) -> Option<String> {
    let source = source?;
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(512).collect())
}

fn sane(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max.max(min))
    } else {
        fallback
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("cannot read or write the profile: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid profile JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[test]
fn positions_are_whole_points() {
    let mut profile = Profile::default();
    profile.canvas.width = 1920.0;
    profile.canvas.height = 1080.0;
    profile.indicators[0].x = 650.8;
    profile.indicators[0].y = 1018.4;
    profile.texts.push(TextItem {
        x: 1355.9995,
        y: 643.19934,
        ..TextItem::default()
    });
    profile.sanitise();
    assert_eq!(profile.indicators[0].x, 651.0);
    assert_eq!(profile.indicators[0].y, 1018.0);
    assert_eq!(profile.texts[0].x, 1356.0);
    assert_eq!(profile.texts[0].y, 643.0);
}

#[test]
fn texts_are_sanitised_and_round_trip() {
    let mut profile = Profile::default();
    profile.texts.push(TextItem {
        name: "  flare ".to_string(),
        anchor: String::new(),
        search: [10, 20, 4, 4],
        scale: 0,
        x: f32::NAN,
        y: 10.0,
        size: 500.0,
        prefix: "x".to_string(),
        suffix: String::new(),
        visible: true,
        ..TextItem::default()
    });
    profile.sanitise();
    let text = &profile.texts[0];
    assert_eq!(text.name, "flare");
    assert_eq!(text.anchor, "flare");
    assert_eq!(text.search[2], 8);
    assert_eq!(text.scale, 1);
    assert!(text.size <= 120.0);
    let json = serde_json::to_string(&profile).expect("serialize");
    let back: Profile = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(profile, back);
}
#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> (Readout, FuelStatus) {
        (
            Readout {
                valid: true,
                aircraft: None,
                ias_mps: Some(250.0),
                tas_mps: Some(300.0),
                mach: Some(0.9),
                altitude_m: Some(3000.0),
                vertical_speed_mps: Some(12.0),
                load_factor: Some(4.5),
                aoa_deg: Some(3.0),
                heading_deg: Some(90.0),
                pitch_deg: Some(2.0),
                fuel_kg: Some(1000.0),
                fuel_flow_kg_min: Some(300.0),
                flaps_percent: Some(20.0),
                gear_percent: Some(80.0),
                airbrake_percent: Some(25.0),
                throttle_percent: Some(110.0),
                rpm: Some(13_000.0),
                thrust_kgf: Some(10_000.0),
                oil_temperature_c: Some(90.0),
                coolant_temperature_c: Some(95.0),
                ..Readout::default()
            },
            FuelStatus {
                flow_kg_min: Some(300.0),
                endurance_min: Some(2.0),
            },
        )
    }

    fn derived_frame() -> Readout {
        Readout {
            valid: true,
            tas_mps: Some(250.0),
            altitude_m: Some(3000.0),
            vertical_speed_mps: Some(-12.5),
            load_factor: Some(4.0),
            roll_rate_deg_s: Some(90.0),
            fuel_kg: Some(1500.0),
            fuel_capacity_kg: Some(2000.0),
            fuel_flow_kg_min: Some(300.0),
            engines: vec![
                EngineReadout {
                    rpm: Some(2500.0),
                    thrust_kgf: Some(5000.0),
                    power_hp: Some(1000.0),
                    ..EngineReadout::default()
                },
                EngineReadout {
                    rpm: Some(2400.0),
                    ..EngineReadout::default()
                },
            ],
            ..Readout::default()
        }
    }

    #[test]
    fn derived_fields_follow_the_flight_model() {
        let readout = derived_frame();
        let fuel = FuelStatus::default();
        let dynamics = Dynamics::default();
        let value = |field: Field| {
            field
                .value_for(&readout, &fuel, &dynamics, 1)
                .expect("value")
        };

        let horizontal = (250.0_f64.powi(2) - 12.5_f64.powi(2)).sqrt() * 3.6;
        assert!((value(Field::HorizontalSpeedKmh) - horizontal).abs() < 0.01);
        let glide = 3000.0 * horizontal / 3.6 / 12.5;
        assert!((value(Field::GlideRangeM) - glide).abs() < 1.0);
        let lateral = (4.0_f64.powi(2) - 1.0).sqrt();
        let turn_rate = (9.806_65 * lateral / 250.0).to_degrees();
        assert!((value(Field::TurnRateDegS) - turn_rate).abs() < 1e-6);
        assert!((value(Field::TurnRadiusM) - 250.0 * 250.0 / (9.806_65 * lateral)).abs() < 0.01);
        assert!((value(Field::RollTimeS) - 4.0).abs() < 1e-9);
        assert!((value(Field::FuelPercent) - 75.0).abs() < 1e-9);
        assert!((value(Field::Bsfc) - 18_000.0).abs() < 1e-6);
        assert!((value(Field::Tsfc) - 3.6).abs() < 1e-9);
        assert!(
            (value(Field::SpecificEnergyJkg) - (9.806_65 * 3000.0 + 250.0 * 250.0 / 2.0)).abs()
                < 1e-6
        );
    }

    #[test]
    fn renamed_and_duration_fields_are_labelled_as_asked() {
        assert_eq!(Field::LoadFactor.label(), "G");
        assert_eq!(Field::FuelPercent.label(), "FUEL MAX");
        assert_eq!(Field::FuelPercent.unit(), "%");
        assert_eq!(Field::WaterTemperatureC.label(), "WATER");
        assert_eq!(Field::HeadTemperatureC.label(), "HEAD");
        assert_eq!(Field::WepTimeS.format(65.0, 0), "1:05");
        assert_eq!(Field::EnduranceMin.format(4.77, 0), "4:46");
    }

    #[test]
    fn engine_fields_select_an_engine_by_suffix() {
        let readout = derived_frame();
        let fuel = FuelStatus::default();
        let dynamics = Dynamics::default();

        assert_eq!(
            Field::value_by_name("rpm", &readout, &fuel, &dynamics),
            Some(2500.0)
        );
        assert_eq!(
            Field::value_by_name("rpm_2", &readout, &fuel, &dynamics),
            Some(2400.0)
        );
        assert_eq!(
            Field::value_by_name("oil_temperature_c_2", &readout, &fuel, &dynamics),
            None
        );
        assert_eq!(
            Field::value_by_name("ias_kmh_2", &readout, &fuel, &dynamics),
            None
        );
        assert_eq!(
            Field::from_name("coolant_temperature_c"),
            Some(Field::WaterTemperatureC)
        );
    }

    #[test]
    fn indicators_get_an_engine_suffix_only_when_they_need_one() {
        let first = Indicator::new(Field::Rpm, 0.0, 0.0);
        assert_eq!(first.label(), "RPM");
        let second = Indicator {
            engine: 2,
            ..Indicator::new(Field::Rpm, 0.0, 0.0)
        };
        assert_eq!(second.label(), "RPM 2");
        let custom = Indicator {
            engine: 3,
            label: Some("мой RPM".to_string()),
            ..Indicator::new(Field::Rpm, 0.0, 0.0)
        };
        assert_eq!(custom.label(), "мой RPM");
        let speed = Indicator {
            engine: 3,
            ..Indicator::new(Field::IasKmh, 0.0, 0.0)
        };
        assert_eq!(speed.label(), "IAS");
    }

    #[test]
    fn old_coolant_name_still_loads() {
        let indicator: Indicator =
            serde_json::from_str(r#"{"field":"coolant_temperature_c","x":1,"y":2}"#)
                .expect("old profile");
        assert_eq!(indicator.field, Field::WaterTemperatureC);
        assert_eq!(indicator.engine, 1);
    }

    #[test]
    fn a_non_default_engine_round_trips() {
        let indicator = Indicator {
            engine: 2,
            ..Indicator::new(Field::Rpm, 4.0, 8.0)
        };
        let json = serde_json::to_string(&indicator).expect("serialize");
        assert!(json.contains("\"engine\":2"), "{json}");
        let back: Indicator = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.engine, 2);
        assert_eq!(back.field, Field::Rpm);
    }

    #[test]
    fn engine_defaults_are_not_written_into_new_profiles() {
        let indicator = Indicator::new(Field::Rpm, 0.0, 0.0);
        let json = serde_json::to_string(&indicator).expect("serialize");
        assert!(!json.contains("\"engine\""), "{json}");
        let mut profile = Profile {
            indicators: vec![Indicator {
                engine: 99,
                ..Indicator::new(Field::Rpm, 0.0, 0.0)
            }],
            ..Profile::default()
        };
        profile.sanitise();
        assert_eq!(profile.indicators[0].engine, MAX_ENGINES);
    }

    #[test]
    fn every_field_has_a_label_and_a_sample() {
        for field in Field::ALL {
            assert!(!field.label().is_empty(), "{field:?}");
            assert!(field.sample().is_finite(), "{field:?}");
        }
    }

    #[test]
    fn values_come_from_the_readout_and_the_fuel_estimate() {
        let (readout, fuel) = frame();
        assert_eq!(Field::IasKmh.value(&readout, &fuel), Some(900.0));
        assert_eq!(Field::IasMps.value(&readout, &fuel), Some(250.0));
        assert_eq!(Field::Mach.value(&readout, &fuel), Some(0.9));
        assert_eq!(Field::AltitudeM.value(&readout, &fuel), Some(3000.0));
        assert_eq!(Field::LoadFactor.value(&readout, &fuel), Some(4.5));
        assert_eq!(Field::FuelKg.value(&readout, &fuel), Some(1000.0));
        assert_eq!(Field::EnduranceMin.value(&readout, &fuel), Some(2.0));
        assert_eq!(Field::GearPercent.value(&readout, &fuel), Some(80.0));
        assert_eq!(Field::ThrustKgf.value(&readout, &fuel), Some(10_000.0));
    }

    #[test]
    fn endurance_is_a_duration_not_a_decimal() {
        assert_eq!(Field::EnduranceMin.format(4.766, 1), "4:46");
        assert_eq!(Field::EnduranceMin.format(65.2, 1), "1:05:12");
        assert_eq!(Field::IasKmh.format(845.4, 0), "845");
        assert_eq!(Field::Mach.format(f64::NAN, 2), "—");
    }

    #[test]
    fn the_default_profile_is_seven_indicators_inside_the_canvas() {
        let profile = Profile::default();
        assert_eq!(profile.version, PROFILE_VERSION);
        assert_eq!(profile.indicators.len(), 7);
        assert_eq!(profile.indicators[0].field, Field::IasKmh);
        assert_eq!(profile.indicators[6].field, Field::AirbrakePercent);
        for indicator in &profile.indicators {
            assert!(indicator.x >= 0.0 && indicator.x < profile.canvas.width);
            assert!(indicator.y >= 0.0 && indicator.y < profile.canvas.height);
        }
    }

    #[test]
    fn missing_overrides_fall_back_to_the_field_defaults() {
        let indicator = Indicator::new(Field::TasKmh, 0.0, 0.0);
        assert_eq!(indicator.label(), "TAS");
        assert_eq!(indicator.unit(), "km/h");
        assert_eq!(indicator.decimals(), 0);
    }

    #[test]
    fn rules_pick_the_first_matching_colour() {
        let mut indicator = Indicator::new(Field::LoadFactor, 0.0, 0.0);
        indicator.color = Some("#f5f5f5".to_string());
        indicator.rules = vec![
            Rule::new(Condition::Above, 8.0, "#ff5555"),
            Rule::new(Condition::Above, 4.0, "#ffaa33"),
        ];
        assert_eq!(indicator.value_color(Some(9.0)), Some("#ff5555"));
        assert_eq!(indicator.value_color(Some(5.0)), Some("#ffaa33"));
        assert_eq!(indicator.value_color(Some(1.0)), Some("#f5f5f5"));
        assert_eq!(indicator.value_color(None), Some("#f5f5f5"));
    }

    #[test]
    fn below_rules_and_strict_boundaries() {
        let mut indicator = Indicator::new(Field::EnduranceMin, 0.0, 0.0);
        indicator.rules = vec![Rule::new(Condition::Below, 5.0, "#ffaa33")];
        assert_eq!(indicator.value_color(Some(4.9)), Some("#ffaa33"));
        assert_eq!(indicator.value_color(Some(5.0)), None);
        assert_eq!(indicator.value_color(Some(5.1)), None);
    }

    #[test]
    fn field_names_round_trip() {
        for field in Field::ALL {
            assert_eq!(Field::from_name(field.name()), Some(*field));
            assert!(field.sample().is_finite());
        }
        assert_eq!(Field::from_name("nope"), None);
    }

    #[test]
    fn expressions_replace_the_field_defaults() {
        let mut indicator = Indicator::new(Field::IasKmh, 0.0, 0.0);
        assert_eq!(indicator.label(), "IAS");
        indicator.expression = Some("ias_kmh / 2".to_string());
        assert_eq!(indicator.label(), "");
        assert_eq!(indicator.unit(), "");
        assert_eq!(indicator.decimals(), 1);

        indicator.label = Some("HALF".to_string());
        assert_eq!(indicator.label(), "HALF");
    }

    #[test]
    fn expression_rules_can_use_multiple_fields() {
        let mut indicator = Indicator::new(Field::LoadFactor, 0.0, 0.0);
        indicator.rules = vec![
            Rule::when("load_factor > 8 && gear_percent > 0", "#ff5555"),
            Rule::new(Condition::Above, 4.0, "#ffaa33"),
        ];
        let value = Some(9.0);
        assert_eq!(
            indicator.value_color_with(value, |source| {
                assert_eq!(source, "load_factor > 8 && gear_percent > 0");
                Some(true)
            }),
            Some("#ff5555")
        );
        assert_eq!(indicator.value_color(value), Some("#ffaa33"));
    }

    #[test]
    fn empty_expressions_are_removed() {
        let mut profile = Profile::default();
        profile.indicators[0].expression = Some("   ".to_string());
        profile.indicators[0].show_if = Some(" gear_percent > 0 ".to_string());
        profile.sanitise();
        assert_eq!(profile.indicators[0].expression, None);
        assert_eq!(
            profile.indicators[0].show_if.as_deref(),
            Some("gear_percent > 0")
        );
    }

    #[test]
    fn smoothing_is_optional_and_clamped() {
        let mut profile = Profile::default();
        assert_eq!(profile.indicators[0].smoothing_seconds(), None);
        profile.indicators[0].smoothing_ms = Some(0);
        profile.sanitise();
        assert_eq!(profile.indicators[0].smoothing_ms, None);
        profile.indicators[0].smoothing_ms = Some(99_999);
        profile.sanitise();
        assert_eq!(profile.indicators[0].smoothing_ms, Some(5000));
        assert_eq!(profile.indicators[0].smoothing_seconds(), Some(5.0));
    }

    #[test]
    fn colours_parse_and_format() {
        assert_eq!(parse_color("#ff8800"), Some([255, 136, 0]));
        assert_eq!(parse_color("00aa10"), Some([0, 170, 16]));
        assert_eq!(parse_color("#abc"), None);
        assert_eq!(format_color([255, 136, 0]), "#ff8800");
    }

    #[test]
    fn sanitise_drops_invalid_rules_and_colours() {
        let mut profile = Profile::default();
        profile.indicators[0].color = Some("nope".to_string());
        profile.indicators[0].rules = vec![
            Rule::new(Condition::Above, 1.0, "#ff0000"),
            Rule::new(Condition::Above, f64::NAN, "#00ff00"),
            Rule::new(Condition::Above, 2.0, "bad"),
        ];
        profile.sanitise();
        assert_eq!(profile.indicators[0].color, None);
        assert_eq!(profile.indicators[0].rules.len(), 1);
        assert_eq!(profile.indicators[0].rules[0].color, "#ff0000");
    }

    #[test]
    fn a_profile_round_trips_through_json() {
        let dir =
            std::env::temp_dir().join(format!("wtaid-hud-{}-{}", std::process::id(), line!()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("profile.json");
        let mut profile = Profile::default();
        profile.indicators[0].label = Some("SPEED".to_string());
        profile.indicators[0].x = 42.0;
        profile.save(&path).expect("save");
        assert_eq!(Profile::load(&path).expect("load"), profile);
    }

    #[test]
    fn the_monitor_canvas_is_usable() {
        let canvas = Canvas::primary_monitor();
        assert!(canvas.width >= 100.0 && canvas.width <= 8192.0);
        assert!(canvas.height >= 100.0 && canvas.height <= 8192.0);
    }

    #[test]
    fn alerts_have_defaults_and_are_sanitised() {
        let mut profile = Profile::default();
        assert!(profile.alerts.is_empty());

        let mut alert = Alert::new(" load_factor > 8 ");
        alert.tone_hz = 99_999.0;
        alert.duration_ms = 1;
        alert.volume = 9.0;
        alert.repeat_ms = Some(1);
        profile.alerts.push(alert);
        profile.alerts.push(Alert::new("   "));
        profile.alerts.push(Alert::new("endurance_min < 2"));
        profile.sanitise();

        assert_eq!(profile.alerts.len(), 2);
        let alert = &profile.alerts[0];
        assert_eq!(alert.when, "load_factor > 8");
        assert_eq!(alert.tone_hz, 4000.0);
        assert_eq!(alert.duration_ms, 20);
        assert_eq!(alert.volume, 1.0);
        assert_eq!(alert.repeat_ms, Some(50));
        assert!(alert.enabled);
    }

    #[test]
    fn threshold_alerts_point_at_canvas_indicators() {
        let mut profile = Profile::default();
        let count = profile.indicators.len();
        assert!(count > 2);

        let mut alert = Alert::threshold(2, 8.0);
        alert.condition = Condition::Below;
        alert.looped = true;
        profile.alerts.push(alert);
        // Out of range: dropped after sanitise.
        profile.alerts.push(Alert::threshold(999, 1.0));
        // Both forms at once: the indicator wins.
        let mut both = Alert::threshold(0, 5.0);
        both.when = "load_factor > 8".to_string();
        profile.alerts.push(both);
        profile.sanitise();

        assert_eq!(profile.alerts.len(), 2);
        let threshold = &profile.alerts[0];
        assert_eq!(threshold.indicator, Some(2));
        assert!(threshold.when.is_empty());
        assert_eq!(threshold.condition, Condition::Below);
        assert_eq!(threshold.value, 8.0);
        assert!(threshold.looped);
        assert_eq!(profile.alerts[1].indicator, Some(0));
        assert!(profile.alerts[1].when.is_empty());
    }

    #[test]
    fn alerts_round_trip_through_json() {
        let mut profile = Profile::default();
        profile.alerts.push(Alert::new("endurance_min < 2"));
        profile.alerts[0].file = Some("sounds/fuel.wav".to_string());
        profile.alerts[0].repeat_ms = Some(10_000);
        let text = serde_json::to_string(&profile).expect("serialise");
        let parsed: Profile = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed.alerts, profile.alerts);
    }

    #[test]
    fn threshold_alert_selection_survives_a_file_round_trip() {
        let mut profile = Profile::default();
        let mut alert = Alert::threshold(2, 8.0);
        alert.condition = Condition::Below;
        profile.alerts.push(alert);
        let path = std::env::temp_dir().join("wtaid-alert-round-trip.json");
        profile.save(&path).expect("save");
        let loaded = Profile::load(&path).expect("load");
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.alerts.len(), 1);
        assert_eq!(loaded.alerts[0].indicator, Some(2));
        assert!(loaded.alerts[0].when.is_empty());
    }

    #[test]
    fn threshold_alerts_round_trip_through_json() {
        let mut profile = Profile::default();
        let mut alert = Alert::threshold(1, 5.0);
        alert.condition = Condition::Below;
        alert.looped = true;
        alert.file = Some("sounds/low.ogg".to_string());
        profile.alerts.push(alert);
        let text = serde_json::to_string(&profile).expect("serialise");
        assert!(text.contains("\"looped\":true"), "{text}");
        let parsed: Profile = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed.alerts, profile.alerts);
        assert_eq!(parsed.alerts[0].indicator, Some(1));
        assert_eq!(parsed.alerts[0].condition, Condition::Below);
    }

    #[test]
    fn show_if_can_be_a_threshold_instead_of_a_formula() {
        let mut indicator = Indicator::new(Field::IasKmh, 0.0, 0.0);
        indicator.show_if = Some("gear_percent > 0".to_string());
        indicator.show_if_condition = Some(Condition::Below);
        indicator.show_if_value = 300.0;
        let mut profile = Profile {
            indicators: vec![indicator],
            ..Profile::default()
        };
        profile.sanitise();
        let indicator = &profile.indicators[0];
        assert_eq!(indicator.show_if, None);
        assert_eq!(indicator.show_if_condition, Some(Condition::Below));
        assert_eq!(indicator.show_if_value, 300.0);

        let text = serde_json::to_string(&profile).expect("serialise");
        let parsed: Profile = serde_json::from_str(&text).expect("parse");
        assert_eq!(
            parsed.indicators[0].show_if_condition,
            Some(Condition::Below)
        );
    }

    #[test]
    fn canvas_fit_covers_2k_and_4k_monitors() {
        let full_hd = Canvas {
            width: 1920.0,
            height: 1080.0,
        };
        let qhd = Canvas {
            width: 2560.0,
            height: 1440.0,
        };
        let uhd = Canvas {
            width: 3840.0,
            height: 2160.0,
        };
        assert!((full_hd.fit_factor(full_hd) - 1.0).abs() < 1e-6);
        assert!((full_hd.fit_factor(qhd) - 2560.0 / 1920.0).abs() < 1e-6);
        assert!((full_hd.fit_factor(uhd) - 2.0).abs() < 1e-6);
        // 4K at 200% Windows scaling has the same logical size as 1080p.
        assert!((full_hd.fit_factor(full_hd) - 1.0).abs() < 1e-6);
        // A small custom panel is not stretched to the screen.
        let panel = Canvas {
            width: 320.0,
            height: 320.0,
        };
        assert!((panel.fit_factor(full_hd) - 1.0).abs() < 1e-6);
        // An old 1366x768 profile also adapts to 1440p.
        let laptop = Canvas {
            width: 1366.0,
            height: 768.0,
        };
        assert!((laptop.fit_factor(qhd) - 2560.0 / 1366.0).abs() < 1e-4);
    }

    #[test]
    fn text_search_scales_for_2k_and_4k() {
        let mut item = TextItem {
            search: [50, 180, 220, 100],
            scale: 2,
            ..TextItem::default()
        };
        assert_eq!(item.scaled_search(1920, 1080), Some([50, 180, 220, 100]));
        assert_eq!(item.scaled_search(2560, 1440), Some([67, 240, 293, 133]));
        assert_eq!(item.scaled_search(3840, 2160), Some([100, 360, 440, 200]));
        assert_eq!(item.ocr_scale_at(item.resolution_scale(2160)), 1);
        item.reference_height = 2160;
        assert_eq!(item.scaled_search(3840, 2160), Some([50, 180, 220, 100]));
        assert_eq!(item.resolution_scale(2160), 1.0);
    }

    #[test]
    fn old_text_items_assume_1080p_calibration() {
        let item: TextItem = serde_json::from_str(
            r#"{"name":"flare","anchor":"flare","search":[50,180,220,100],"scale":2}"#,
        )
        .expect("legacy text item");
        assert_eq!(item.reference_width, 1920);
        assert_eq!(item.reference_height, 1080);
        assert_eq!(item.scaled_search(2560, 1440), Some([67, 240, 293, 133]));
    }

    #[test]
    fn rescale_canvas_scales_positions_and_fonts() {
        let mut profile = Profile {
            canvas: Canvas {
                width: 1920.0,
                height: 1080.0,
            },
            indicators: vec![Indicator::new(Field::IasKmh, 100.0, 200.0)],
            texts: vec![TextItem {
                x: 50.0,
                y: 100.0,
                size: 20.0,
                ..TextItem::default()
            }],
            ..Profile::default()
        };
        profile.indicators[0].width = 160.0;
        profile.indicators[0].size = 20.0;
        profile.rescale_canvas(Canvas {
            width: 3840.0,
            height: 2160.0,
        });
        assert_eq!(profile.canvas.width, 3840.0);
        assert_eq!(profile.indicators[0].x, 200.0);
        assert_eq!(profile.indicators[0].y, 400.0);
        assert_eq!(profile.indicators[0].width, 320.0);
        assert_eq!(profile.indicators[0].size, 40.0);
        assert_eq!(profile.texts[0].x, 100.0);
        assert_eq!(profile.texts[0].y, 200.0);
        assert_eq!(profile.texts[0].size, 40.0);
    }

    #[test]
    fn sanitise_clamps_hand_edited_values() {
        let mut profile = Profile::default();
        profile.canvas.width = 10.0;
        profile.canvas.height = f32::INFINITY;
        profile.indicators[0].x = 9999.0;
        profile.indicators[0].size = -3.0;
        profile.sanitise();
        assert!((profile.canvas.width - 100.0).abs() < f32::EPSILON);
        assert!((profile.canvas.height - 320.0).abs() < f32::EPSILON);
        assert!(profile.indicators[0].x <= profile.canvas.width);
        assert!((profile.indicators[0].size - 8.0).abs() < f32::EPSILON);
    }
}
