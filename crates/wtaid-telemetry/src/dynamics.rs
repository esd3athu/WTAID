//! Values that need the previous frame.
//!
//! Acceleration and specific excess power are derivatives, and WEP time is an
//! integral, so they cannot be read from a single snapshot. [`DynamicsMonitor`]
//! keeps the last sample and returns smoothed values in the same units the HUD
//! draws.
//!
//! The monitor is fed once per telemetry frame, in order. A gap longer than two
//! seconds, a missing airspeed or leaving the aircraft resets the history
//! instead of producing a spike.

use crate::filter::TimeEma;
use crate::hud::Readout;

/// Standard gravity, m/s².
const GRAVITY: f64 = 9.806_65;
/// Longest gap used for a derivative, milliseconds. Longer pauses are a
/// loading screen or a lost connection, not a flight manoeuvre.
const MAX_GAP_MS: u64 = 2_000;
/// Shortest gap used for a derivative, milliseconds.
const MIN_GAP_MS: u64 = 30;

/// Derived values for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Dynamics {
    /// Longitudinal acceleration, m/s².
    pub acceleration_mps2: Option<f64>,
    /// Specific excess power, m/s.
    pub sep_mps: Option<f64>,
    /// Time spent at full afterburner since the aircraft was entered, seconds.
    pub wep_seconds: f64,
}

/// Rolling state for [`Dynamics`].
#[derive(Debug)]
pub struct DynamicsMonitor {
    /// Time, true airspeed and specific energy of the previous frame.
    last: Option<(u64, f64, f64)>,
    acceleration: TimeEma,
    sep: TimeEma,
    wep_seconds: f64,
}

impl Default for DynamicsMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicsMonitor {
    /// A monitor with no history.
    #[must_use]
    pub fn new() -> Self {
        Self {
            last: None,
            acceleration: TimeEma::new(0.5),
            sep: TimeEma::new(0.5),
            wep_seconds: 0.0,
        }
    }

    /// Forget the aircraft: no derivative across a sortie boundary, and the WEP
    /// timer starts from zero next time.
    pub fn reset(&mut self) {
        self.last = None;
        self.acceleration.reset();
        self.sep.reset();
        self.wep_seconds = 0.0;
    }

    /// Feed one frame and read the derived values.
    pub fn update(&mut self, t_ms: u64, readout: &Readout) -> Dynamics {
        if !readout.valid {
            self.reset();
            return Dynamics::default();
        }
        let (Some(tas), Some(altitude)) = (readout.tas_mps, readout.altitude_m) else {
            self.last = None;
            self.acceleration.reset();
            self.sep.reset();
            return Dynamics {
                wep_seconds: self.wep_seconds,
                ..Dynamics::default()
            };
        };
        let energy = GRAVITY * altitude + tas * tas / 2.0;
        let mut acceleration = None;
        let mut sep = None;

        if let Some((last_ms, last_tas, last_energy)) = self.last {
            if t_ms < last_ms {
                self.last = Some((t_ms, tas, energy));
                self.acceleration.reset();
                self.sep.reset();
                return Dynamics {
                    wep_seconds: self.wep_seconds,
                    ..Dynamics::default()
                };
            }
            let gap = t_ms - last_ms;
            if (MIN_GAP_MS..=MAX_GAP_MS).contains(&gap) {
                let seconds = gap as f64 / 1000.0;
                let raw_acceleration = ((tas - last_tas) / seconds).clamp(-100.0, 100.0);
                let raw_sep = ((energy - last_energy) / seconds).clamp(-5_000.0, 5_000.0);
                acceleration = Some(self.acceleration.push(raw_acceleration, t_ms));
                sep = Some(self.sep.push(raw_sep, t_ms));
                if readout
                    .throttle_percent
                    .is_some_and(|throttle| throttle >= 110.0)
                {
                    self.wep_seconds += seconds;
                }
            }
        }

        self.last = Some((t_ms, tas, energy));
        Dynamics {
            acceleration_mps2: acceleration,
            sep_mps: sep,
            wep_seconds: self.wep_seconds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(tas_mps: f64, altitude_m: f64, throttle: f64) -> Readout {
        Readout {
            valid: true,
            tas_mps: Some(tas_mps),
            altitude_m: Some(altitude_m),
            throttle_percent: Some(throttle),
            ..Readout::default()
        }
    }

    #[test]
    fn acceleration_and_sep_follow_the_previous_frame() {
        let mut monitor = DynamicsMonitor::new();
        monitor.update(1_000, &frame(100.0, 1_000.0, 100.0));
        // 10 m/s faster after 1 s, 50 m higher.
        let dynamics = monitor.update(2_000, &frame(110.0, 1_050.0, 100.0));
        let acceleration = dynamics.acceleration_mps2.expect("acceleration");
        assert!(
            (acceleration - 10.0).abs() < 0.5,
            "acceleration = {acceleration}"
        );
        let sep = dynamics.sep_mps.expect("sep");
        // Specific energy grew by g*50 + (110²-100²)/2 = 490 + 1050 = 1540 J/kg.
        assert!((sep - 1_540.0).abs() < 20.0, "sep = {sep}");
    }

    #[test]
    fn wep_time_accumulates_only_at_full_throttle_and_resets() {
        let mut monitor = DynamicsMonitor::new();
        monitor.update(1_000, &frame(100.0, 1_000.0, 110.0));
        monitor.update(2_000, &frame(100.0, 1_000.0, 110.0));
        monitor.update(3_000, &frame(100.0, 1_000.0, 100.0));
        let dynamics = monitor.update(4_000, &frame(100.0, 1_000.0, 100.0));
        assert!((dynamics.wep_seconds - 1.0).abs() < 0.01);
        monitor.reset();
        assert_eq!(
            monitor
                .update(5_000, &frame(100.0, 1_000.0, 110.0))
                .wep_seconds,
            0.0
        );
    }

    #[test]
    fn a_long_gap_does_not_spike_the_derivatives() {
        let mut monitor = DynamicsMonitor::new();
        monitor.update(1_000, &frame(100.0, 1_000.0, 100.0));
        let dynamics = monitor.update(10_000, &frame(200.0, 2_000.0, 100.0));
        assert_eq!(dynamics.acceleration_mps2, None);
        assert_eq!(dynamics.sep_mps, None);
    }
}
