//! Fuel flow and endurance for the HUD.
//!
//! `/indicators` reports `fuel_consume` in kg/min, and that is the source when
//! it is usable. Some aircraft however always report `0` there, so the HUD
//! needs a fallback: differentiate the fuel gauge. Take the drop between a
//! sample a few seconds old and the current one, divide by the elapsed time,
//! and that is the flow.
//!
//! The same rate turns the remaining fuel into endurance:
//!
//! ```text
//! flow       = (fuel_then - fuel_now) / (t_now - t_then)     kg/min
//! endurance  = fuel_now / flow                               minutes
//! ```
//!
//! The gauge is sampled from `/indicators` `fuel` (three decimals). `/state`
//! `Mfuel` is whole kilograms and only a fallback: at 300 kg/min one kilogram
//! of rounding is 15 kg/min of noise over a four-second window.
//!
//! The estimate is deliberately stateful and owned by the overlay loop, one
//! instance per session. Replay and live polling feed it the same way, so a
//! recording exercises the exact code path a flight does.

use std::collections::VecDeque;

use crate::hud::Readout;

/// How far back the gauge looks. Long enough to see a drop at low power, short
/// enough to follow a throttle change.
pub const DEFAULT_WINDOW_MS: u64 = 8_000;

/// Minimum span before a rate is reported. Shorter windows amplify rounding.
pub const DEFAULT_MIN_SPAN_MS: u64 = 4_000;

/// A fuel increase larger than this between samples is a refuel, a respawn or
/// an aircraft change, not a measurement, and restarts the window.
///
/// Smaller increases are noise: `/state` reports whole kilograms, and a live
/// reading was seen to step up by a couple of kilograms after a hiccup. Those
/// samples are clamped to the previous value instead of throwing the window
/// away, otherwise the endurance indicator blinks out for seconds at a time.
const RESET_JUMP_KG: f64 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    t_ms: u64,
    fuel_kg: f64,
}

/// Fuel numbers for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FuelStatus {
    /// Fuel flow, kg/min, positive while burning. Reported when the game
    /// provides a usable value, otherwise measured from the gauge.
    pub flow_kg_min: Option<f64>,
    /// Time until the tanks are empty at the current flow, minutes. `None`
    /// while the engine is off or the flow is not known yet.
    pub endurance_min: Option<f64>,
}

/// Stateful fuel flow estimator. Feed it every frame, in order.
#[derive(Debug, Clone)]
pub struct FuelMonitor {
    samples: VecDeque<Sample>,
    window_ms: u64,
    min_span_ms: u64,
}

impl Default for FuelMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl FuelMonitor {
    /// A monitor with the default window.
    #[must_use]
    pub fn new() -> Self {
        Self::with_window(DEFAULT_WINDOW_MS, DEFAULT_MIN_SPAN_MS)
    }

    /// A monitor with an explicit window. `min_span_ms` is clamped to the
    /// window so a rate is never derived from a span the window has dropped.
    #[must_use]
    pub fn with_window(window_ms: u64, min_span_ms: u64) -> Self {
        Self {
            samples: VecDeque::new(),
            window_ms,
            min_span_ms: min_span_ms.min(window_ms),
        }
    }

    /// Forget the history, e.g. after loading a different recording.
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    /// Feed one frame. `t_ms` is the frame timestamp, the same clock that
    /// produced it (`fetched_at_ms`, or `t_ms` when replaying).
    pub fn update(&mut self, t_ms: u64, readout: &Readout) -> FuelStatus {
        let measured = self.measure(t_ms, readout.fuel_kg);

        // A reported flow is authoritative when it is positive. Zero is the
        // known-broken value on some aircraft, and an engine that is really off
        // also produces a zero measured rate, so nothing is lost by treating
        // zero as "use the gauge".
        let reported = readout
            .fuel_flow_kg_min
            .filter(|flow| flow.is_finite() && *flow > 0.0);
        let flow_kg_min = reported.or(measured);

        let endurance_min = match (readout.fuel_kg, flow_kg_min) {
            (Some(fuel), Some(flow)) if flow > 0.0 && fuel > 0.0 => Some(fuel / flow),
            _ => None,
        };

        FuelStatus {
            flow_kg_min,
            endurance_min,
        }
    }

    /// kg/min from the gauge alone, `None` until the window has a long enough
    /// span.
    fn measure(&mut self, t_ms: u64, fuel_kg: Option<f64>) -> Option<f64> {
        // A frame without a fuel reading breaks the history: the next drop
        // would span the gap and understate the flow.
        let Some(mut fuel) = fuel_kg.filter(|fuel| fuel.is_finite() && *fuel >= 0.0) else {
            self.samples.clear();
            return None;
        };

        if let Some(last) = self.samples.back().copied() {
            if t_ms < last.t_ms || fuel > last.fuel_kg + RESET_JUMP_KG {
                self.samples.clear();
            } else {
                if fuel > last.fuel_kg {
                    // Whole-kilogram rounding: no measurable change.
                    fuel = last.fuel_kg;
                }
                if t_ms == last.t_ms {
                    self.samples.pop_back();
                }
            }
        }

        self.samples.push_back(Sample {
            t_ms,
            fuel_kg: fuel,
        });

        let newest = *self.samples.back()?;
        while self.samples.len() > 1
            && newest
                .t_ms
                .saturating_sub(self.samples.front().expect("checked non-empty").t_ms)
                > self.window_ms
        {
            self.samples.pop_front();
        }

        let oldest = *self
            .samples
            .iter()
            .find(|sample| newest.t_ms.saturating_sub(sample.t_ms) >= self.min_span_ms)?;
        let seconds = (newest.t_ms - oldest.t_ms) as f64 / 1000.0;
        if seconds <= 0.0 {
            return None;
        }

        let burned_kg = oldest.fuel_kg - newest.fuel_kg;
        // Refuelling or a sensor jump is not a flow; report zero instead of a
        // negative burn.
        Some((burned_kg / seconds * 60.0).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readout(fuel_kg: Option<f64>, reported_flow: Option<f64>) -> Readout {
        Readout {
            fuel_kg,
            fuel_flow_kg_min: reported_flow,
            ..Readout::default()
        }
    }

    /// A flight burning `kg_per_second`, sampled at 20 Hz.
    fn burn(
        monitor: &mut FuelMonitor,
        start_t_ms: u64,
        start_kg: f64,
        kg_per_second: f64,
        seconds: u64,
    ) -> FuelStatus {
        let fuel = |step: u64| start_kg - kg_per_second * (step as f64 * 0.05);
        let mut status = monitor.update(start_t_ms, &readout(Some(fuel(0)), Some(0.0)));
        for step in 1..=seconds * 20 {
            status = monitor.update(
                start_t_ms + step * 50,
                &readout(Some(fuel(step)), Some(0.0)),
            );
        }
        status
    }

    #[test]
    fn waits_for_a_long_enough_span() {
        let mut monitor = FuelMonitor::new();
        for step in 0..80 {
            let t_ms = step * 50; // 4 s minus one frame
            let fuel = 1000.0 - 2.0 * (t_ms as f64 / 1000.0);
            let status = monitor.update(t_ms, &readout(Some(fuel), Some(0.0)));
            assert_eq!(status.flow_kg_min, None, "reported no history yet");
        }
        let status = monitor.update(4_000, &readout(Some(992.0), Some(0.0)));
        assert_eq!(status.flow_kg_min, Some(120.0));
    }

    #[test]
    fn measures_the_burn_rate_from_the_gauge() {
        let mut monitor = FuelMonitor::new();
        // 5 kg/s is 300 kg/min, and 1000 kg lasts 200 s.
        let status = burn(&mut monitor, 0, 1000.0, 5.0, 10);
        let flow = status.flow_kg_min.expect("window is long enough");
        assert!((flow - 300.0).abs() < 0.1, "flow = {flow}");
        let endurance = status.endurance_min.expect("flow is positive");
        // 10 s at 5 kg/s leaves 950 kg, which lasts 190 s at 300 kg/min.
        assert!(
            (endurance - 950.0 / 300.0).abs() < 0.01,
            "endurance = {endurance}"
        );
    }

    #[test]
    fn reported_flow_wins_over_the_gauge() {
        let mut monitor = FuelMonitor::new();
        // The gauge does not move at all, but the game reports 300 kg/min.
        let status = monitor.update(0, &readout(Some(1000.0), Some(300.0)));
        assert_eq!(status.flow_kg_min, Some(300.0));
        assert!((status.endurance_min.unwrap() - 1000.0 / 300.0).abs() < 1e-9);
    }

    #[test]
    fn a_constant_gauge_is_zero_flow_and_no_endurance() {
        let mut monitor = FuelMonitor::new();
        let status = burn(&mut monitor, 0, 1000.0, 0.0, 10);
        assert_eq!(status.flow_kg_min, Some(0.0));
        assert_eq!(status.endurance_min, None);
    }

    #[test]
    fn refuelling_restarts_the_window() {
        let mut monitor = FuelMonitor::new();
        burn(&mut monitor, 0, 1000.0, 5.0, 10);

        // Tanks topped up by 500 kg: the old trend no longer means anything.
        let status = monitor.update(10_100, &readout(Some(1500.0), Some(0.0)));
        assert_eq!(status.flow_kg_min, None);

        let status = burn(&mut monitor, 10_100, 1500.0, 5.0, 10);
        assert!((status.flow_kg_min.unwrap() - 300.0).abs() < 0.1);
    }

    #[test]
    fn a_small_upward_step_is_rounding_noise() {
        let mut monitor = FuelMonitor::new();
        let status = burn(&mut monitor, 0, 1000.0, 5.0, 10);
        assert!((status.flow_kg_min.unwrap() - 300.0).abs() < 0.1);

        // `/state` reports whole kilograms; after a hiccup a reading can step
        // up by a couple of kilograms without any refuelling. The window must
        // survive, and endurance with it.
        let status = monitor.update(10_050, &readout(Some(952.0), Some(0.0)));
        let flow = status.flow_kg_min.expect("history survives a small step");
        assert!((250.0..=350.0).contains(&flow), "flow = {flow}");
        assert!(status.endurance_min.is_some());

        // And the trend carries on from there.
        let status = burn(&mut monitor, 10_100, 950.0, 5.0, 6);
        let flow = status.flow_kg_min.expect("window refilled");
        assert!((flow - 300.0).abs() < 20.0, "flow = {flow}");
        assert!(status.endurance_min.is_some());
    }

    #[test]
    fn a_gap_in_the_data_does_not_create_a_fake_rate() {
        let mut monitor = FuelMonitor::new();
        burn(&mut monitor, 0, 1000.0, 5.0, 10);

        // Ten minutes later with less fuel: the window must have expired, so
        // there is no span to compare and no rate to report.
        let status = monitor.update(600_000, &readout(Some(900.0), Some(0.0)));
        assert_eq!(status.flow_kg_min, None);
    }

    #[test]
    fn missing_fuel_clears_the_history() {
        let mut monitor = FuelMonitor::new();
        burn(&mut monitor, 0, 1000.0, 5.0, 10);

        let status = monitor.update(10_050, &readout(None, None));
        assert_eq!(status.flow_kg_min, None);

        // One sample is not a trend, even if the next frame has fuel again.
        let status = monitor.update(10_100, &readout(Some(949.0), Some(0.0)));
        assert_eq!(status.flow_kg_min, None);
    }
}
