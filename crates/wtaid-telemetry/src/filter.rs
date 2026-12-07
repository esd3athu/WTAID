//! Lightweight smoothing filters for jittery telemetry.
//!
//! AoA, vertical speed and G-load are sampled discretely and move in visible
//! steps at the default polling rate. Both filters work on `f64` and are cheap
//! enough to run per field at 20-60 Hz.

/// Exponentially weighted moving average.
///
/// `alpha` is the weight of the newest sample: `1.0` passes samples through
/// unchanged, `0.1` is heavy smoothing.
#[derive(Debug, Clone, Copy)]
pub struct Ema {
    alpha: f64,
    value: Option<f64>,
}

impl Ema {
    /// Create a filter with the given smoothing factor, clamped to `0.0..=1.0`.
    #[must_use]
    pub fn new(alpha: f64) -> Self {
        Self {
            alpha: alpha.clamp(0.0, 1.0),
            value: None,
        }
    }

    /// Feed a sample and return the filtered value. The first sample is passed
    /// through unchanged so the filter starts at the real value, not at zero.
    pub fn push(&mut self, sample: f64) -> f64 {
        let filtered = match self.value {
            None => sample,
            Some(previous) => previous + self.alpha * (sample - previous),
        };
        self.value = Some(filtered);
        filtered
    }

    /// Last filtered value, if any sample was pushed.
    #[must_use]
    pub fn value(&self) -> Option<f64> {
        self.value
    }

    /// Forget all samples, for example after a profile switch.
    pub fn reset(&mut self) {
        self.value = None;
    }
}

/// Time-based exponential moving average.
///
/// The weight of a new sample depends on the elapsed time since the previous
/// one, so the result is the same at 20 Hz and at 60 Hz. `tau` is the time
/// constant in seconds: larger is smoother and laggier. A gap longer than two
/// seconds (a pause or a dropout) restarts the filter, and the first sample
/// after a reset passes through unchanged.
#[derive(Debug, Clone, Copy)]
pub struct TimeEma {
    tau_seconds: f64,
    value: Option<f64>,
    last_ms: Option<u64>,
}

impl TimeEma {
    /// A filter with the given time constant, clamped to `1 ms..=60 s`.
    #[must_use]
    pub fn new(tau_seconds: f64) -> Self {
        Self {
            tau_seconds: tau_seconds.clamp(0.001, 60.0),
            value: None,
            last_ms: None,
        }
    }

    /// Change the time constant without forgetting the current value.
    pub fn set_tau(&mut self, tau_seconds: f64) {
        self.tau_seconds = tau_seconds.clamp(0.001, 60.0);
    }

    /// Feed a sample taken at `t_ms`. Returns the filtered value.
    pub fn push(&mut self, sample: f64, t_ms: u64) -> f64 {
        if !sample.is_finite() {
            self.reset();
            return sample;
        }
        let Some(last_ms) = self.last_ms else {
            self.value = Some(sample);
            self.last_ms = Some(t_ms);
            return sample;
        };
        if t_ms < last_ms {
            self.value = Some(sample);
            self.last_ms = Some(t_ms);
            return sample;
        }
        if t_ms == last_ms {
            return self.value.unwrap_or(sample);
        }

        let seconds = (t_ms - last_ms) as f64 / 1000.0;
        let previous = self.value.unwrap_or(sample);
        if seconds > 2.0 {
            self.value = Some(sample);
            self.last_ms = Some(t_ms);
            return sample;
        }

        let alpha = 1.0 - (-seconds / self.tau_seconds).exp();
        let filtered = previous + alpha * (sample - previous);
        self.value = Some(filtered);
        self.last_ms = Some(t_ms);
        filtered
    }

    /// Last filtered value, if any sample was pushed.
    #[must_use]
    pub fn value(&self) -> Option<f64> {
        self.value
    }

    /// Forget all samples.
    pub fn reset(&mut self) {
        self.value = None;
        self.last_ms = None;
    }
}

/// Median of the last three samples.
///
/// Rejects single-frame spikes (a bad poll, a dropped packet) while adding less
/// lag than a moving average.
#[derive(Debug, Clone, Copy, Default)]
pub struct Median3 {
    window: [f64; 3],
    filled: usize,
}

impl Median3 {
    /// Create an empty filter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a sample and return the current median.
    pub fn push(&mut self, sample: f64) -> f64 {
        if self.filled < 3 {
            self.window[self.filled] = sample;
            self.filled += 1;
        } else {
            self.window.rotate_left(1);
            self.window[2] = sample;
        }

        match self.filled {
            0 => sample,
            1 => self.window[0],
            2 => (self.window[0] + self.window[1]) / 2.0,
            _ => median_of_three(self.window),
        }
    }

    /// Number of samples seen so far, capped at three.
    #[must_use]
    pub fn filled(&self) -> usize {
        self.filled
    }

    /// Forget all samples.
    pub fn reset(&mut self) {
        self.filled = 0;
    }
}

fn median_of_three(values: [f64; 3]) -> f64 {
    let [a, b, c] = values;
    // max(min(a, b), min(max(a, b), c))
    a.min(b).max(a.max(b).min(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ema_starts_at_first_sample() {
        let mut ema = Ema::new(0.5);
        assert_eq!(ema.push(10.0), 10.0);
        assert_eq!(ema.value(), Some(10.0));
    }

    #[test]
    fn time_ema_starts_at_the_first_sample() {
        let mut ema = TimeEma::new(0.5);
        assert_eq!(ema.push(10.0, 1_000), 10.0);
        assert_eq!(ema.value(), Some(10.0));
    }

    #[test]
    fn time_ema_weights_by_elapsed_time() {
        let mut ema = TimeEma::new(1.0);
        ema.push(0.0, 0);
        let first = ema.push(10.0, 1_000);
        assert!((first - 6.321_2).abs() < 0.002, "first = {first}");
        let second = ema.push(10.0, 2_000);
        assert!((second - 8.646_6).abs() < 0.002, "second = {second}");
        // The same timestamp is not a new sample.
        assert!((ema.push(0.0, 2_000) - second).abs() < f64::EPSILON);
    }

    #[test]
    fn time_ema_restarts_after_a_gap() {
        let mut ema = TimeEma::new(0.5);
        ema.push(0.0, 0);
        assert_eq!(ema.push(100.0, 3_000), 100.0);
        assert_eq!(ema.push(200.0, 2_000), 200.0);
    }

    #[test]
    fn time_ema_can_forget() {
        let mut ema = TimeEma::new(0.5);
        ema.push(10.0, 0);
        ema.reset();
        assert_eq!(ema.value(), None);
        assert_eq!(ema.push(5.0, 1_000), 5.0);
    }

    #[test]
    fn ema_moves_towards_new_samples() {
        let mut ema = Ema::new(0.5);
        ema.push(0.0);
        assert_eq!(ema.push(10.0), 5.0);
        assert_eq!(ema.push(10.0), 7.5);
    }

    #[test]
    fn ema_alpha_is_clamped() {
        let mut ema = Ema::new(5.0);
        ema.push(0.0);
        assert_eq!(ema.push(1.0), 1.0);
    }

    #[test]
    fn ema_reset_restarts_from_sample() {
        let mut ema = Ema::new(0.1);
        ema.push(100.0);
        ema.reset();
        assert_eq!(ema.push(1.0), 1.0);
    }

    #[test]
    fn median3_rejects_a_single_spike() {
        let mut filter = Median3::new();
        filter.push(10.0);
        filter.push(10.0);
        filter.push(10.0);
        assert_eq!(filter.push(1000.0), 10.0);
        assert_eq!(filter.push(10.0), 10.0);
    }

    #[test]
    fn median3_warms_up_without_lagging() {
        let mut filter = Median3::new();
        assert_eq!(filter.push(5.0), 5.0);
        assert_eq!(filter.push(7.0), 6.0);
        assert_eq!(filter.push(9.0), 7.0);
        assert_eq!(filter.filled(), 3);
    }

    #[test]
    fn median3_follows_a_real_trend() {
        let mut filter = Median3::new();
        for value in [0.0, 10.0, 20.0, 30.0] {
            filter.push(value);
        }
        assert_eq!(filter.push(40.0), 30.0);
    }
}
