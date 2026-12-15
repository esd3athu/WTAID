//! Sound alerts for wtaid.
//!
//! The profile owns the alert list; the overlay owns an [`AlertEngine`] that
//! decides when a condition turns true, and a [`SoundPlayer`] that plays a
//! built-in tone or a WAV/OGG file.
//!
//! Audio is Windows-only for now (`rodio`/`cpal`, default WASAPI shared mode,
//! so the game keeps its own sound). On other platforms the player is a no-op,
//! which keeps the crate and the workspace testable without ALSA headers.
//!
//! Triggers are edge-based: a condition that becomes true plays once, and an
//! alert with `repeat_ms` replays while the condition stays true. Leaving the
//! aircraft or switching profiles resets the engine so stale states cannot fire
//! on re-entry.

#[cfg(windows)]
use std::cell::RefCell;
#[cfg(windows)]
use std::collections::{HashMap, HashSet};
#[cfg(windows)]
use std::fs::File;
#[cfg(windows)]
use std::io::BufReader;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
#[cfg(windows)]
use std::time::SystemTime;

#[cfg(windows)]
use rodio::Source;

use wtaid_hud::Alert;

/// Global attenuation for alert sounds.
///
/// The volume slider is a linear 0–1 control, but the raw amplitude is too
/// hot when mixed over the game: a comfortable level used to be 5–8 %. At
/// 0.15 the same level sits at 40–50 %, leaving the top of the slider as a
/// reserve for quiet systems. The old fade-out bug made a single tone almost
/// silent, so looping seemed much louder than a one-shot; both now use this
/// same gain.
#[cfg(windows)]
const ALERT_GAIN: f32 = 0.15;

/// Effective linear gain for a slider value.
#[cfg(windows)]
fn alert_gain(volume: f32) -> f32 {
    (volume * ALERT_GAIN).clamp(0.0, 1.0)
}

#[cfg(windows)]
#[derive(Clone)]
struct DecodedSound {
    modified: Option<SystemTime>,
    channels: u16,
    sample_rate: u32,
    samples: Vec<f32>,
}

/// Plays short sounds through the system mixer.
pub struct SoundPlayer {
    #[cfg(windows)]
    stream: Option<rodio::OutputStream>,
    /// One sink per looping alert, so a loop can be stopped when its condition
    /// goes false.
    #[cfg(windows)]
    loops: RefCell<HashMap<usize, rodio::Sink>>,
    /// Missing or undecodable files are logged once, not on every repeat.
    #[cfg(windows)]
    reported: RefCell<HashSet<PathBuf>>,
    /// Decoded sound files, so repeated alerts do not reopen and decode the
    /// file on every repeat.
    #[cfg(windows)]
    sounds: RefCell<HashMap<PathBuf, DecodedSound>>,
}

impl std::fmt::Debug for SoundPlayer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SoundPlayer")
            .field("available", &self.available())
            .finish()
    }
}

impl Default for SoundPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundPlayer {
    /// Open the default output device. Failure is not fatal: the overlay keeps
    /// running without sound and the settings window reports it.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            let stream = match rodio::OutputStreamBuilder::open_default_stream() {
                Ok(mut stream) => {
                    stream.log_on_drop(false);
                    Some(stream)
                }
                Err(error) => {
                    eprintln!("wtaid: no audio output device: {error}");
                    None
                }
            };
            Self {
                stream,
                loops: RefCell::new(HashMap::new()),
                reported: RefCell::new(HashSet::new()),
                sounds: RefCell::new(HashMap::new()),
            }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }

    /// Whether an output device was opened.
    #[must_use]
    pub fn available(&self) -> bool {
        #[cfg(windows)]
        {
            self.stream.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Play a short sine tone.
    pub fn play_tone(&self, hz: f32, duration_ms: u32, volume: f32) {
        #[cfg(windows)]
        {
            let Some(stream) = &self.stream else {
                return;
            };
            let duration = std::time::Duration::from_millis(u64::from(duration_ms.clamp(20, 2000)));
            // `fade_out` starts at the beginning of its input in rodio 0.21,
            // so it turned the whole tone into a 20 ms blip. Keep the short
            // fade-in and let `take_duration` end the tone; the duration is
            // what the user sets in the profile.
            let source = rodio::source::SineWave::new(hz.clamp(80.0, 4000.0))
                .take_duration(duration)
                .amplify(alert_gain(volume))
                .fade_in(std::time::Duration::from_millis(10));
            stream.mixer().add(source);
        }
        #[cfg(not(windows))]
        {
            let _ = (hz, duration_ms, volume);
        }
    }

    /// Play a continuous tone until [`SoundPlayer::stop_loop`]. The tone
    /// duration is not used: a loop is a steady tone.
    pub fn play_tone_loop(&self, index: usize, hz: f32, volume: f32) {
        #[cfg(windows)]
        {
            let Some(stream) = &self.stream else {
                return;
            };
            self.stop_loop(index);
            let sink = rodio::Sink::connect_new(stream.mixer());
            let source = rodio::source::SineWave::new(hz.clamp(80.0, 4000.0))
                .amplify(alert_gain(volume))
                .fade_in(std::time::Duration::from_millis(10));
            sink.append(source);
            self.loops.borrow_mut().insert(index, sink);
        }
        #[cfg(not(windows))]
        {
            let _ = (index, hz, volume);
        }
    }

    /// Open a WAV/OGG file, logging a missing or undecodable file once.
    #[cfg(windows)]
    fn open_decoder(&self, path: &Path) -> Option<rodio::Decoder<BufReader<File>>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) => {
                if self.reported.borrow_mut().insert(path.to_path_buf()) {
                    eprintln!("wtaid: cannot open sound {}: {error}", path.display());
                }
                return None;
            }
        };
        match rodio::Decoder::new(BufReader::new(file)) {
            Ok(decoder) => Some(decoder),
            Err(error) => {
                if self.reported.borrow_mut().insert(path.to_path_buf()) {
                    eprintln!("wtaid: cannot decode sound {}: {error}", path.display());
                }
                None
            }
        }
    }

    /// Decode a WAV/OGG file once and cache the samples until its mtime changes.
    #[cfg(windows)]
    fn decoded(&self, path: &Path) -> Option<DecodedSound> {
        let modified = std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok();
        if let Some(cached) = self.sounds.borrow().get(path) {
            if cached.modified == modified {
                return Some(cached.clone());
            }
        }
        let mut decoder = self.open_decoder(path)?;
        let channels = decoder.channels();
        let sample_rate = decoder.sample_rate();
        let samples: Vec<f32> = decoder.by_ref().collect();
        if samples.is_empty() {
            return None;
        }
        let sound = DecodedSound {
            modified,
            channels,
            sample_rate,
            samples,
        };
        {
            let mut cache = self.sounds.borrow_mut();
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(path.to_path_buf(), sound.clone());
        }
        Some(sound)
    }

    /// Loop a WAV or OGG file until [`SoundPlayer::stop_loop`].
    pub fn play_file_loop(&self, index: usize, path: &Path, volume: f32) {
        #[cfg(windows)]
        {
            let Some(stream) = &self.stream else {
                return;
            };
            let Some(sound) = self.decoded(path) else {
                return;
            };
            self.stop_loop(index);
            let sink = rodio::Sink::connect_new(stream.mixer());
            let source =
                rodio::buffer::SamplesBuffer::new(sound.channels, sound.sample_rate, sound.samples);
            sink.append(source.repeat_infinite().amplify(alert_gain(volume)));
            self.loops.borrow_mut().insert(index, sink);
        }
        #[cfg(not(windows))]
        {
            let _ = (index, path, volume);
        }
    }

    /// Stop the loop belonging to the alert at `index`, if one is playing.
    pub fn stop_loop(&self, index: usize) {
        #[cfg(windows)]
        {
            if let Some(sink) = self.loops.borrow_mut().remove(&index) {
                sink.stop();
            }
        }
        #[cfg(not(windows))]
        {
            let _ = index;
        }
    }

    /// Stop every loop, for example when leaving the aircraft or changing the
    /// profile.
    pub fn stop_all_loops(&self) {
        #[cfg(windows)]
        {
            for (_, sink) in self.loops.borrow_mut().drain() {
                sink.stop();
            }
        }
    }

    /// Play a WAV or OGG file.
    pub fn play_file(&self, path: &Path, volume: f32) {
        #[cfg(windows)]
        {
            let Some(stream) = &self.stream else {
                return;
            };
            if let Some(sound) = self.decoded(path) {
                let source = rodio::buffer::SamplesBuffer::new(
                    sound.channels,
                    sound.sample_rate,
                    sound.samples,
                );
                stream.mixer().add(source.amplify(alert_gain(volume)));
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (path, volume);
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct AlertState {
    was_true: bool,
    last_play_ms: Option<u64>,
    looping: bool,
}

/// What the player should do with a looping alert this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopAction {
    /// Start the sound: the condition just became true.
    Start,
    /// Stop the sound: the condition went false or the alert was disabled.
    Stop,
    /// Leave the sound alone.
    Keep,
}

/// Edge and repeat tracking for the profile's alerts.
#[derive(Debug, Clone, Default)]
pub struct AlertEngine {
    states: Vec<AlertState>,
}

impl AlertEngine {
    /// A fresh engine with no history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget every state, for example after leaving the aircraft.
    pub fn reset(&mut self) {
        self.states.clear();
    }

    /// Whether this alert should play now. `condition` is the evaluated
    /// expression; `t_ms` is the frame timestamp.
    pub fn should_play(&mut self, index: usize, alert: &Alert, condition: bool, t_ms: u64) -> bool {
        if self.states.len() <= index {
            self.states.resize(index + 1, AlertState::default());
        }
        let state = &mut self.states[index];
        if !alert.enabled || !condition {
            state.was_true = false;
            return false;
        }

        let due = if !state.was_true {
            true
        } else {
            match alert.repeat_ms {
                Some(repeat) if repeat > 0 => state
                    .last_play_ms
                    .is_none_or(|last| t_ms.saturating_sub(last) >= u64::from(repeat)),
                _ => false,
            }
        };

        state.was_true = true;
        if due {
            state.last_play_ms = Some(t_ms);
        }
        due
    }

    /// Decide whether a looping alert should start, stop or keep playing.
    ///
    /// `repeat_ms` is ignored for looping alerts: they play until the condition
    /// goes false.
    pub fn loop_action(&mut self, index: usize, alert: &Alert, condition: bool) -> LoopAction {
        if self.states.len() <= index {
            self.states.resize(index + 1, AlertState::default());
        }
        let state = &mut self.states[index];
        let wanted = alert.enabled && alert.looped && condition;
        let action = if wanted && !state.looping {
            LoopAction::Start
        } else if !wanted && state.looping {
            LoopAction::Stop
        } else {
            LoopAction::Keep
        };
        state.looping = wanted;
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(repeat_ms: Option<u32>) -> Alert {
        let mut alert = Alert::new("load_factor > 8");
        alert.repeat_ms = repeat_ms;
        alert
    }

    #[test]
    fn a_rising_edge_plays_once() {
        let mut engine = AlertEngine::new();
        let alert = alert(None);
        assert!(engine.should_play(0, &alert, true, 0));
        assert!(!engine.should_play(0, &alert, true, 50));
        assert!(!engine.should_play(0, &alert, false, 100));
        assert!(engine.should_play(0, &alert, true, 150));
    }

    #[test]
    fn repeat_plays_while_true() {
        let mut engine = AlertEngine::new();
        let alert = alert(Some(100));
        assert!(engine.should_play(0, &alert, true, 0));
        assert!(!engine.should_play(0, &alert, true, 50));
        assert!(engine.should_play(0, &alert, true, 100));
        assert!(!engine.should_play(0, &alert, true, 150));
        assert!(!engine.should_play(0, &alert, false, 200));
        assert!(engine.should_play(0, &alert, true, 250));
    }

    #[test]
    fn disabled_alerts_never_play() {
        let mut engine = AlertEngine::new();
        let mut alert = alert(Some(100));
        alert.enabled = false;
        assert!(!engine.should_play(0, &alert, true, 0));
        assert!(!engine.should_play(0, &alert, true, 500));
    }

    #[cfg(windows)]
    #[test]
    fn the_slider_is_attenuated_for_the_game() {
        assert!((alert_gain(0.4) - 0.06).abs() < 1e-6);
        assert!((alert_gain(0.5) - 0.075).abs() < 1e-6);
        assert!((alert_gain(1.0) - ALERT_GAIN).abs() < 1e-6);
        assert_eq!(alert_gain(-2.0), 0.0);
    }

    #[test]
    fn a_looping_alert_starts_and_stops_once() {
        let mut engine = AlertEngine::new();
        let mut alert = alert(None);
        alert.looped = true;

        assert_eq!(engine.loop_action(0, &alert, false), LoopAction::Keep);
        assert_eq!(engine.loop_action(0, &alert, true), LoopAction::Start);
        assert_eq!(engine.loop_action(0, &alert, true), LoopAction::Keep);
        assert_eq!(engine.loop_action(0, &alert, false), LoopAction::Stop);
        assert_eq!(engine.loop_action(0, &alert, false), LoopAction::Keep);
    }

    #[test]
    fn a_disabled_loop_never_starts() {
        let mut engine = AlertEngine::new();
        let mut alert = alert(None);
        alert.looped = true;
        alert.enabled = false;
        assert_eq!(engine.loop_action(0, &alert, true), LoopAction::Keep);
    }

    #[test]
    fn reset_starts_from_a_fresh_edge() {
        let mut engine = AlertEngine::new();
        let alert = alert(None);
        assert!(engine.should_play(0, &alert, true, 0));
        engine.reset();
        assert!(engine.should_play(0, &alert, true, 10));
    }

    #[test]
    fn alerts_are_independent() {
        let mut engine = AlertEngine::new();
        let alert = alert(None);
        assert!(engine.should_play(0, &alert, true, 0));
        assert!(engine.should_play(1, &alert, true, 0));
        assert!(!engine.should_play(0, &alert, true, 10));
        assert!(!engine.should_play(1, &alert, true, 10));
    }
}
