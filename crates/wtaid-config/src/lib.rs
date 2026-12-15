//! Persistent settings and runtime files shared by the GUI and the overlay.
//!
//! All user data lives in a `config` directory next to the executable, so the
//! build folders are portable and the data can be copied between versions as a
//! single folder:
//!
//! * `config/config.json` — user settings, edited by the settings window and
//!   watched by the overlay;
//! * `config/window.json` — the overlay's last position, owned by the overlay;
//!   the GUI only writes it to reset the position;
//! * `overlay.heartbeat` — a PID refreshed every two seconds by the overlay, so
//!   the GUI can tell whether it is running without any IPC. It stays next to
//!   the executable because it belongs to a running process, not to user data.
//!
//! Splitting ownership avoids the merge problem of two processes writing one
//! file: the GUI never needs to preserve a position it does not care about, and
//! the overlay never overwrites a slider the user is dragging.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

/// Schema version written into new configs.
pub const CONFIG_VERSION: u32 = 1;

/// Default local game URL.
pub const DEFAULT_URL: &str = "http://127.0.0.1:8111";

/// How often the overlay should refresh the heartbeat.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(2);

/// A heartbeat older than this means the overlay is gone.
pub const HEARTBEAT_STALE: Duration = Duration::from_secs(5);

/// Language of the settings window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Russian.
    Russian,
    /// English (the default, so the first launch is readable for most users).
    #[default]
    English,
}

/// Everything in `config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Schema version, for migrations.
    pub version: u32,
    /// Window appearance and behaviour.
    pub overlay: OverlayConfig,
    /// Where telemetry comes from.
    pub telemetry: TelemetryConfig,
    /// Global hotkey settings.
    pub hotkeys: HotkeyConfig,
    /// Optional per-aircraft profile switching.
    pub aircraft: AircraftBinding,
    /// Settings-window language.
    pub language: Language,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            overlay: OverlayConfig::default(),
            telemetry: TelemetryConfig::default(),
            hotkeys: HotkeyConfig::default(),
            aircraft: AircraftBinding::default(),
            language: Language::default(),
        }
    }
}

/// Optional automatic profile switching by aircraft type.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AircraftBinding {
    /// Switch profiles when the player enters an aircraft with a mapping.
    pub enabled: bool,
    /// Profile for aircraft without a mapping. Empty keeps the current one.
    pub default_profile: String,
    /// `/indicators` `type` → profile file stem.
    pub profiles: BTreeMap<String, String>,
}

impl AircraftBinding {
    /// Profile mapped to an aircraft type.
    #[must_use]
    pub fn profile_for(&self, aircraft: &str) -> Option<&str> {
        self.profiles.get(aircraft).map(String::as_str)
    }

    /// Trim keys, drop empty entries and sanitise profile names.
    pub fn sanitise(&mut self) {
        self.default_profile = self.default_profile.trim().to_string();
        if !self.default_profile.is_empty() {
            self.default_profile = profile_name(&self.default_profile);
        }
        self.profiles = self
            .profiles
            .iter()
            .filter_map(|(aircraft, profile)| {
                let aircraft = aircraft.trim();
                if aircraft.is_empty() || profile.trim().is_empty() {
                    None
                } else {
                    Some((aircraft.to_string(), profile_name(profile)))
                }
            })
            .collect();
    }
}

/// Overlay window settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    /// Draw the HUD. `false` keeps the window alive but empty, so hotkeys still
    /// work and the overlay can be shown again.
    pub visible: bool,
    /// Text and window scale, clamped to `0.5..=2.0`.
    pub scale: f32,
    /// Alpha of the optional dark panel behind the text, `0..=255`.
    pub backdrop: u8,
    /// Let the mouse go through the overlay to the game.
    pub click_through: bool,
    /// Hide the HUD while the player is not in an aircraft.
    pub hide_in_hangar: bool,
    /// Hide the HUD while War Thunder is minimized or in the background.
    pub hide_when_minimized: bool,
    /// HUD repaint rate in Hz, clamped to `10..=120`.
    pub refresh_hz: f64,
    /// Profile file stem in the profiles directory.
    pub profile: String,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            visible: true,
            scale: 1.0,
            backdrop: 0,
            click_through: true,
            hide_in_hangar: false,
            hide_when_minimized: true,
            refresh_hz: 50.0,
            profile: "default".to_string(),
        }
    }
}

/// Telemetry source settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Base URL of the game's local server.
    pub url: String,
    /// Poll rate in Hz, clamped to `1..=60`.
    pub poll_hz: f64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            url: DEFAULT_URL.to_string(),
            poll_hz: 20.0,
        }
    }
}

/// Global hotkey settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    /// Register the hotkeys at all.
    pub enabled: bool,
    /// Modifier chord used with the arrows and the action keys.
    pub modifiers: HotkeyModifiers,
    /// Points per frame while an arrow is held.
    pub move_step: f32,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            modifiers: HotkeyModifiers::AltShift,
            move_step: 2.0,
        }
    }
}

/// Which modifiers the global hotkeys use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyModifiers {
    /// `Alt+Shift` (the default).
    #[default]
    AltShift,
    /// `Ctrl+Alt`, for users whose layout switch uses `Alt+Shift`.
    CtrlAlt,
}

impl Config {
    /// Read a config, or return an error the caller can log and replace with
    /// defaults.
    ///
    /// # Errors
    ///
    /// Propagates I/O and JSON errors.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path)?;
        let mut config: Self = serde_json::from_str(&text)?;
        config.sanitise();
        Ok(config)
    }

    /// Read a config, falling back to defaults with a warning.
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        match Self::load(path) {
            Ok(config) => config,
            Err(ConfigError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                Self::default()
            }
            Err(error) => {
                eprintln!(
                    "wtaid: cannot read {} ({error}), using defaults",
                    path.display()
                );
                Self::default()
            }
        }
    }

    /// Remember the current settings, replacing the file atomically enough for
    /// a crash to leave either the old or the new version.
    ///
    /// # Errors
    ///
    /// Propagates I/O and JSON errors.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        write_json(path, self, true)
    }

    /// Load the latest file, apply a change and save it. This is the safe way
    /// for the overlay to toggle a setting without clobbering an edit the GUI
    /// has just written.
    ///
    /// # Errors
    ///
    /// Propagates the same errors as [`Config::save`].
    pub fn update(path: &Path, change: impl FnOnce(&mut Self)) -> Result<Self, ConfigError> {
        let mut config = Self::load_or_default(path);
        change(&mut config);
        config.sanitise();
        config.save(path)?;
        Ok(config)
    }

    /// Clamp values that a hand-edited file could get wrong.
    pub fn sanitise(&mut self) {
        self.version = CONFIG_VERSION;
        self.overlay.scale = if self.overlay.scale.is_finite() {
            self.overlay.scale.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.overlay.refresh_hz = if self.overlay.refresh_hz.is_finite() {
            self.overlay.refresh_hz.clamp(10.0, 120.0)
        } else {
            50.0
        };
        self.telemetry.poll_hz = if self.telemetry.poll_hz.is_finite() {
            self.telemetry.poll_hz.clamp(1.0, 60.0)
        } else {
            20.0
        };
        self.hotkeys.move_step = if self.hotkeys.move_step.is_finite() {
            self.hotkeys.move_step.clamp(1.0, 8.0)
        } else {
            2.0
        };
        self.telemetry.url = self.telemetry.url.trim().trim_end_matches('/').to_string();
        if self.telemetry.url.is_empty() {
            self.telemetry.url = DEFAULT_URL.to_string();
        }
        self.overlay.profile = profile_name(&self.overlay.profile);
        self.aircraft.sanitise();
    }
}

/// The overlay's last window position, in logical points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// `None` means the default position.
    pub position: Option<[f32; 2]>,
}

impl WindowState {
    /// Read the window state, defaulting on a missing or broken file.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut state) = serde_json::from_str::<Self>(&text) else {
            return Self::default();
        };
        if let Some([x, y]) = state.position {
            if !x.is_finite() || !y.is_finite() {
                state.position = None;
            }
        }
        state
    }

    /// Write the window state.
    ///
    /// # Errors
    ///
    /// Propagates I/O and JSON errors.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        write_json(path, self, true)
    }
}

/// Transient editor state shared with the overlay: which indicators are
/// selected. Kept out of `config.json` and the profile so a selection click does
/// not rewrite the user's layout.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    /// Indices into `Profile::indicators`. Empty means "all".
    pub selected: Vec<usize>,
}

impl UiState {
    /// Read the state, defaulting on a missing or broken file.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// Write the state.
    ///
    /// # Errors
    ///
    /// Propagates I/O and JSON errors.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        write_json(path, self, false)
    }

    /// Drop indices that no longer exist, then sort and deduplicate.
    pub fn sanitise(&mut self, count: usize) {
        self.selected.retain(|index| *index < count);
        self.selected.sort_unstable();
        self.selected.dedup();
    }
}

/// Directory that holds the executable, the `models` folder and the runtime
/// heartbeat.
#[must_use]
pub fn base_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Directory for user data: `config` next to the executable.
///
/// Keeping settings, profiles, glyphs and sounds in one folder makes the build
/// portable and lets the user carry the folder between versions. On the first
/// run older data is migrated once, in this order:
///
/// 1. the previous portable layout, where these files sat next to the exe;
/// 2. an older per-user directory: `%APPDATA%\wtaid`, the pre-rename
///    `%APPDATA%\wthud`, or the XDG equivalents.
#[must_use]
pub fn config_dir() -> PathBuf {
    #[cfg(not(test))]
    {
        static MIGRATION: std::sync::Once = std::sync::Once::new();
        MIGRATION.call_once(|| {
            let base = base_dir();
            let target = base.join("config");
            if target.join("config.json").is_file() {
                return;
            }
            if base.join("config.json").is_file() {
                migrate_portable_layout(&base, &target);
            } else if let Some(legacy) = legacy_config_dir() {
                migrate(&legacy, &target);
            }
        });
    }
    base_dir().join("config")
}

/// User files from the pre-`config` portable layout, next to the executable.
const PORTABLE_ITEMS: [&str; 6] = [
    "config.json",
    "selection.json",
    "window.json",
    "profiles",
    "glyphs",
    "sounds",
];

/// Move the old portable layout into `config`, without overwriting newer data.
fn migrate_portable_layout(base: &Path, target: &Path) {
    let _ = fs::create_dir_all(target);
    for name in PORTABLE_ITEMS {
        let from = base.join(name);
        let to = target.join(name);
        if !from.exists() || to.exists() {
            continue;
        }
        if fs::rename(&from, &to).is_err() {
            // The move can fail when another process has the file open; keep
            // the old copy in that case and try again on the next launch.
            if from.is_dir() {
                copy_tree(&from, &to);
            } else {
                let _ = fs::copy(&from, &to);
            }
        }
    }
}

#[cfg(not(test))]
fn legacy_config_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(&appdata).join("wtaid"));
        // The project was called wthud before the rename.
        candidates.push(PathBuf::from(appdata).join("wthud"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        candidates.push(PathBuf::from(&xdg).join("wtaid"));
        candidates.push(PathBuf::from(xdg).join("wthud"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let config = PathBuf::from(home).join(".config");
        candidates.push(config.join("wtaid"));
        candidates.push(config.join("wthud"));
    }
    candidates
        .into_iter()
        .find(|directory| directory.join("config.json").is_file())
}

/// Copy an older per-user directory into the portable one, once.
fn migrate(legacy: &Path, target: &Path) {
    if legacy == target
        || target.join("config.json").exists()
        || !legacy.join("config.json").is_file()
    {
        return;
    }
    copy_tree(legacy, target);
}

fn copy_tree(source: &Path, target: &Path) {
    let Ok(entries) = fs::read_dir(source) else {
        return;
    };
    let _ = fs::create_dir_all(target);
    for entry in entries.flatten() {
        // Runtime files belong to running processes, never copy them.
        let name = entry.file_name();
        if name == "overlay.heartbeat" || name == "pick.json" {
            continue;
        }
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to);
        } else {
            let _ = fs::copy(&from, &to);
        }
    }
}

/// Replace a JSON file atomically enough that a crash leaves either the old or
/// the new version, never a half-written one. Windows refuses to rename over an
/// existing file, so the fallback removes it first.
fn write_json<T: Serialize>(path: &Path, value: &T, pretty: bool) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = if pretty {
        serde_json::to_string_pretty(value)?
    } else {
        serde_json::to_string(value)?
    };
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&temporary, path)?;
    }
    Ok(())
}

/// Last modification time of a watched file, if it can be read.
#[must_use]
pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// `config.json`.
#[must_use]
pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

/// `window.json`.
#[must_use]
pub fn window_state_path() -> PathBuf {
    config_dir().join("window.json")
}

/// `selection.json`.
#[must_use]
pub fn ui_state_path() -> PathBuf {
    config_dir().join("selection.json")
}

/// `config/sounds`: default directory for alert files.
#[must_use]
pub fn sounds_dir() -> PathBuf {
    config_dir().join("sounds")
}

/// Create `sounds` on first launch. Failure is not fatal: the settings window
/// can still show the audio controls and the user can create the directory.
pub fn ensure_sounds_dir() {
    let _ = fs::create_dir_all(sounds_dir());
}

/// Resolve an alert sound path: absolute stays, relative is under the config
/// directory (so `sounds/warning.wav` means `config/sounds/warning.wav`).
#[must_use]
pub fn sound_path(file: &str) -> PathBuf {
    let path = PathBuf::from(file.trim());
    if path.is_absolute() {
        path
    } else {
        config_dir().join(path)
    }
}

/// Directory holding `*.json` glyph template sets.
#[must_use]
pub fn glyphs_dir() -> PathBuf {
    config_dir().join("glyphs")
}

/// Path of a glyph template set by name. The name is sanitised like a profile
/// name, so a hand-edited value cannot escape the directory.
#[must_use]
pub fn glyph_path(name: &str) -> PathBuf {
    glyphs_dir().join(format!("{}.json", profile_name(name)))
}

/// Path of a label anchor by name, next to the glyph templates.
#[must_use]
pub fn anchor_path(name: &str) -> PathBuf {
    glyphs_dir().join(format!("{}.anchor.json", profile_name(name)))
}

/// Directory holding `*.json` indicator profiles.
#[must_use]
pub fn profiles_dir() -> PathBuf {
    config_dir().join("profiles")
}

/// Path of a profile by name. Only alphanumerics, `-` and `_` survive, so a
/// hand-edited value cannot escape the profiles directory.
#[must_use]
pub fn profile_path(name: &str) -> PathBuf {
    profiles_dir().join(format!("{}.json", profile_name(name)))
}

/// Sanitise a profile name to a file stem: ASCII letters, digits, `-` and `_`.
/// An empty result becomes `default`.
#[must_use]
pub fn profile_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || *character == '-' || *character == '_'
        })
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

/// Profile file stems in `directory`, sorted.
#[must_use]
pub fn list_profiles_in(directory: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension()? != "json" {
                return None;
            }
            Some(path.file_stem()?.to_string_lossy().to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Profile file stems in the user's profile directory.
#[must_use]
pub fn list_profiles() -> Vec<String> {
    list_profiles_in(&profiles_dir())
}

/// A free profile name close to `preferred`, appending `-2`, `-3`, ...
#[must_use]
pub fn unique_profile_name_in(directory: &Path, preferred: &str) -> String {
    let base = profile_name(preferred);
    if !directory.join(format!("{base}.json")).exists() {
        return base;
    }
    for suffix in 2..=9999 {
        let candidate = format!("{base}-{suffix}");
        if !directory.join(format!("{candidate}.json")).exists() {
            return candidate;
        }
    }
    format!("{base}-copy")
}

/// A free profile name in the user's profile directory.
#[must_use]
pub fn unique_profile_name(preferred: &str) -> String {
    unique_profile_name_in(&profiles_dir(), preferred)
}

/// `pick.json`: a pending request to pick a text region in the game. It is a
/// runtime request, not user data, so it stays next to the executable.
#[must_use]
pub fn pick_path() -> PathBuf {
    base_dir().join("pick.json")
}

/// `overlay.heartbeat`, next to the executable.
#[must_use]
pub fn heartbeat_path() -> PathBuf {
    base_dir().join("overlay.heartbeat")
}

/// Write the heartbeat with the current PID. Every write refreshes the file
/// modification time.
///
/// # Errors
///
/// Propagates I/O errors.
pub fn write_heartbeat(path: &Path, pid: u32) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, format!("{pid}\n"))
}

/// PID from the heartbeat file, if it parses.
#[must_use]
pub fn heartbeat_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// `true` when the heartbeat was written recently enough to trust.
#[must_use]
pub fn heartbeat_is_fresh(path: &Path, max_age: Duration) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age <= max_age)
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read or write the config: {0}")]
    Io(#[from] io::Error),
    #[error("invalid config JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wtaid-config-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn defaults_round_trip_through_json() {
        let dir = temporary("roundtrip");
        let path = dir.join("config.json");
        let config = Config::default();
        config.save(&path).expect("save");
        assert_eq!(Config::load(&path).expect("load"), config);
    }

    #[test]
    fn a_partial_file_keeps_defaults_for_missing_fields() {
        let dir = temporary("partial");
        let path = dir.join("config.json");
        fs::write(&path, r#"{"overlay":{"scale":1.5}}"#).expect("write");
        let config = Config::load(&path).expect("load");
        assert!((config.overlay.scale - 1.5).abs() < f32::EPSILON);
        assert_eq!(config.telemetry, TelemetryConfig::default());
        assert_eq!(config.version, CONFIG_VERSION);
    }

    #[test]
    fn sanitise_clamps_out_of_range_values() {
        let mut config = Config {
            overlay: OverlayConfig {
                scale: 99.0,
                ..OverlayConfig::default()
            },
            telemetry: TelemetryConfig {
                url: "  http://host:8111/  ".to_string(),
                poll_hz: 0.0,
            },
            hotkeys: HotkeyConfig {
                move_step: f32::NAN,
                ..HotkeyConfig::default()
            },
            ..Config::default()
        };
        config.sanitise();
        assert!((config.overlay.scale - 2.0).abs() < f32::EPSILON);
        assert!((config.telemetry.poll_hz - 1.0).abs() < f64::EPSILON);
        assert!((config.hotkeys.move_step - 2.0).abs() < f32::EPSILON);
        assert_eq!(config.telemetry.url, "http://host:8111");
    }

    #[test]
    fn update_keeps_concurrent_changes() {
        let dir = temporary("update");
        let path = dir.join("config.json");
        let mut config = Config::default();
        config.overlay.backdrop = 10;
        config.save(&path).expect("save");

        let updated =
            Config::update(&path, |config| config.overlay.visible = false).expect("update");
        assert!(!updated.overlay.visible);
        assert_eq!(updated.overlay.backdrop, 10);
    }

    #[test]
    fn window_state_round_trips_and_rejects_nan() {
        let dir = temporary("window");
        let path = dir.join("window.json");
        let state = WindowState {
            position: Some([120.0, 340.0]),
        };
        state.save(&path).expect("save");
        assert_eq!(WindowState::load(&path), state);

        fs::write(&path, r#"{"position":[NaN,1.0]}"#).expect("write");
        assert_eq!(WindowState::load(&path), WindowState::default());
    }

    #[test]
    fn migration_copies_an_older_install_once() {
        let base = std::env::temp_dir().join(format!("wtaid-migrate-{}", std::process::id()));
        let legacy = base.join("legacy");
        let target = base.join("app");
        std::fs::create_dir_all(legacy.join("profiles")).expect("legacy");
        std::fs::create_dir_all(legacy.join("sounds")).expect("sounds");
        std::fs::write(legacy.join("config.json"), b"{}").expect("config");
        std::fs::write(legacy.join("profiles/default.json"), b"{}").expect("profile");
        std::fs::write(legacy.join("sounds/warning.wav"), b"wav").expect("sound");
        std::fs::write(legacy.join("overlay.heartbeat"), b"123").expect("heartbeat");

        migrate(&legacy, &target);
        assert!(target.join("config.json").is_file());
        assert!(target.join("profiles/default.json").is_file());
        assert!(target.join("sounds/warning.wav").is_file());
        assert!(!target.join("overlay.heartbeat").exists());

        // A second call must not overwrite a config the user has since edited.
        std::fs::write(target.join("config.json"), b"mine").expect("edited");
        std::fs::write(legacy.join("config.json"), b"{}").expect("legacy again");
        migrate(&legacy, &target);
        let kept = std::fs::read_to_string(target.join("config.json")).expect("read");
        assert_eq!(kept, "mine");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn portable_layout_moves_user_files_into_config() {
        let base = temporary("portable-layout");
        fs::write(base.join("config.json"), b"{}").expect("config");
        fs::write(base.join("selection.json"), b"{}").expect("selection");
        fs::write(base.join("window.json"), b"{}").expect("window");
        fs::create_dir_all(base.join("profiles")).expect("profiles");
        fs::write(base.join("profiles/default.json"), b"{}").expect("profile");
        fs::create_dir_all(base.join("glyphs")).expect("glyphs");
        fs::write(base.join("glyphs/flare.json"), b"{}").expect("glyph");
        fs::create_dir_all(base.join("sounds")).expect("sounds");
        fs::write(base.join("sounds/warning.wav"), b"wav").expect("sound");
        fs::create_dir_all(base.join("models")).expect("models");
        fs::write(base.join("models/text.onnx"), b"onnx").expect("model");
        fs::write(base.join("overlay.heartbeat"), b"123").expect("heartbeat");
        fs::write(base.join("pick.json"), b"{}").expect("pick");

        let target = base.join("config");
        migrate_portable_layout(&base, &target);

        assert!(target.join("config.json").is_file());
        assert!(target.join("selection.json").is_file());
        assert!(target.join("window.json").is_file());
        assert!(target.join("profiles/default.json").is_file());
        assert!(target.join("glyphs/flare.json").is_file());
        assert!(target.join("sounds/warning.wav").is_file());
        // Runtime files and read-only models stay next to the executable.
        assert!(base.join("models/text.onnx").is_file());
        assert!(base.join("overlay.heartbeat").is_file());
        assert!(base.join("pick.json").is_file());
        assert!(!base.join("config.json").exists());

        // Never overwrite data the new layout already has.
        fs::write(target.join("config.json"), b"mine").expect("edited");
        fs::write(base.join("config.json"), b"{}").expect("legacy again");
        migrate_portable_layout(&base, &target);
        let kept = fs::read_to_string(target.join("config.json")).expect("read");
        assert_eq!(kept, "mine");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn anchor_paths_stay_inside_the_config_directory() {
        assert_eq!(anchor_path("flare"), glyphs_dir().join("flare.anchor.json"));
    }

    #[test]
    fn glyph_paths_stay_inside_the_config_directory() {
        assert_eq!(glyph_path("flare"), glyphs_dir().join("flare.json"));
        assert_eq!(
            glyph_path("../../etc/passwd"),
            glyphs_dir().join("etcpasswd.json")
        );
    }

    #[test]
    fn sound_paths_are_relative_to_the_config_directory() {
        assert_eq!(
            sound_path("sounds/warning.wav"),
            config_dir().join("sounds/warning.wav")
        );
        let absolute = config_dir().join("absolute.wav");
        assert_eq!(sound_path(absolute.to_str().expect("utf-8")), absolute);
    }

    #[test]
    fn selection_state_round_trips_and_is_sanitised() {
        let dir = temporary("selection");
        let path = dir.join("selection.json");
        let state = UiState {
            selected: vec![0, 2, 2, 9],
        };
        state.save(&path).expect("save");
        let mut loaded = UiState::load(&path);
        assert_eq!(loaded.selected, vec![0, 2, 2, 9]);
        loaded.sanitise(3);
        assert_eq!(loaded.selected, vec![0, 2]);
    }

    #[test]
    fn profile_paths_cannot_escape_the_profiles_directory() {
        let directory = profiles_dir();
        assert_eq!(profile_path("default"), directory.join("default.json"));
        assert_eq!(profile_path("../evil"), directory.join("evil.json"));
        assert_eq!(profile_path(""), directory.join("default.json"));
    }

    #[test]
    fn sanitise_repairs_a_profile_name() {
        let mut config = Config::default();
        config.overlay.profile = "../My Profile".to_string();
        config.sanitise();
        assert_eq!(config.overlay.profile, "MyProfile");
    }

    #[test]
    fn aircraft_binding_is_optional_and_sanitised() {
        let mut config: Config = serde_json::from_str(
            r#"{"aircraft":{"enabled":true,"default_profile":" Main ","profiles":{
                " f_16a_block_15_adf ":"F-16 Main",
                "a6m2":"  ",
                "":"x"
            }}}"#,
        )
        .expect("parse");
        config.sanitise();
        assert!(config.aircraft.enabled);
        assert_eq!(
            config.aircraft.profile_for("f_16a_block_15_adf"),
            Some("F-16Main")
        );
        assert_eq!(config.aircraft.profiles.len(), 1);
        assert_eq!(config.aircraft.default_profile, "Main");

        let default = Config::default();
        assert!(!default.aircraft.enabled);
        assert!(default.aircraft.profiles.is_empty());
        assert!(default.aircraft.default_profile.is_empty());
    }

    #[test]
    fn language_defaults_to_english_and_parses_both_names() {
        assert_eq!(Config::default().language, Language::English);
        let config: Config = serde_json::from_str(r#"{"language":"russian"}"#).expect("parse");
        assert_eq!(config.language, Language::Russian);
        let config: Config = serde_json::from_str(r#"{"language":"english"}"#).expect("parse");
        assert_eq!(config.language, Language::English);
    }

    #[test]
    fn profiles_are_listed_and_names_stay_unique() {
        let dir = temporary("profiles");
        assert!(list_profiles_in(&dir).is_empty());
        fs::write(dir.join("alpha.json"), "{}").expect("write");
        fs::write(dir.join("beta.json"), "{}").expect("write");
        fs::write(dir.join("beta.json.tmp"), "{}").expect("write");
        assert_eq!(list_profiles_in(&dir), vec!["alpha", "beta"]);
        assert_eq!(unique_profile_name_in(&dir, "alpha"), "alpha-2");
        assert_eq!(unique_profile_name_in(&dir, "gamma"), "gamma");
        assert_eq!(unique_profile_name_in(&dir, ""), "default");
    }

    #[test]
    fn heartbeat_goes_stale() {
        let dir = temporary("heartbeat");
        let path = dir.join("overlay.heartbeat");
        assert!(!heartbeat_is_fresh(&path, HEARTBEAT_STALE));

        write_heartbeat(&path, 4242).expect("write");
        assert!(heartbeat_is_fresh(&path, HEARTBEAT_STALE));
        assert_eq!(heartbeat_pid(&path), Some(4242));

        fs::remove_file(&path).expect("remove");
        assert!(!heartbeat_is_fresh(&path, HEARTBEAT_STALE));
    }
}
