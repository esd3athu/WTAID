//! The settings window.

use crate::i18n::{tf, tf_pos, tr};
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use wtaid_audio::SoundPlayer;
use wtaid_config::{
    Config, HEARTBEAT_STALE, HotkeyModifiers, Language, UiState, WindowState, heartbeat_is_fresh,
    heartbeat_path, list_profiles, modified, profile_name, profile_path, sound_path, ui_state_path,
    unique_profile_name, window_state_path,
};
use wtaid_expr::Expression;
use wtaid_hud::{
    Alert, Canvas, Condition, Field, Indicator, Profile, Rule, TextItem, format_color, parse_color,
};
use wtaid_telemetry::http::DEFAULT_TIMEOUT;
use wtaid_telemetry::{HttpSource, Poll, TelemetrySource};

const GREEN: egui::Color32 = egui::Color32::from_rgb(120, 200, 120);
const RED: egui::Color32 = egui::Color32::from_rgb(225, 120, 120);
const GREY: egui::Color32 = egui::Color32::from_gray(150);

const FORMULA_HELP: &str = "\
Переменные — имена полей профиля (полный список — во вкладке «Профили»):\n\
ias_kmh, tas_kmh, mach, altitude_m, altitude_ft, radar_altitude_m, \
vertical_speed_mps, load_factor, aoa_deg, aos_deg, heading_deg, pitch_deg, \
roll_angle_deg, roll_rate_deg_s, roll_time_s, turn_rate_deg_s, turn_time_s, \
turn_radius_m, acceleration_mps2, specific_energy_jkg, sep_mps, \
horizontal_speed_kmh, glide_range_m, fuel_kg, fuel_percent, \
fuel_flow_kg_min, endurance_min, bsfc, tsfc, flaps_percent, gear_percent, \
airbrake_percent, aileron_percent, elevator_percent, rudder_percent, \
mixture_percent, radiator_percent, oil_radiator_percent, wing_sweep_percent, \
wing_sweep_lever_percent, nozzle_deg, throttle_percent, rpm, \
manifold_pressure_atm, supercharger_gear, power_hp, thrust_kgf, \
propeller_efficiency_percent, propeller_pitch_deg, oil_temperature_c, \
water_temperature_c, head_temperature_c, wep_time_s.\n\
Двигатель: добавь номер через _2, _3 … _8, например rpm_2 или \
oil_temperature_c_3. Без номера — первый двигатель.\n\n\
Операторы: + - * / %, сравнения > >= < <= == !=, логика && || !, скобки.\n\
Функции: min(a,b), max(a,b), abs(x), clamp(x,lo,hi), sqrt(x), round(x), floor(x), ceil(x). \
Константа pi.\n\n\
Примеры:\n\
(tas_kmh - ias_kmh) / 3.6   — разница TAS и IAS, м/с\n\
load_factor - 1             — избыточная перегрузка\n\
rpm_2 / 100                 — обороты второго двигателя в %\n\
altitude_ft / 1000          — эшелон\n\
endurance_min < 5           — условие для порога\n\n\
Пропущенная переменная, деление на ноль и NaN дают «—». \
В поле значения формула должна давать число, в условиях — true/false.";

const CONDITION_HELP: &str = "\
Логическое выражение из полей профиля, например:\n\
load_factor > 8 && gear_percent > 0\n\
endurance_min < 5\n\n\
Операторы и функции — как в формуле индикатора.";

const OCR_SCALE_HELP: &str = "Во сколько раз увеличивать вырезанную область перед \
распознаванием. Для мелких HUD-цифр (10–16 px) обычно 2; больше — для очень мелких, \
меньше — для крупных.";

/// Start the settings window. Returns when it closes.
///
/// # Errors
///
/// Propagates window creation errors.
pub fn run(config: Config, config_path: PathBuf) -> anyhow::Result<()> {
    let icon = egui::IconData {
        rgba: include_bytes!("../icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(tr("WTAID — настройки"))
            .with_inner_size([720.0, 560.0])
            .with_min_inner_size([620.0, 480.0])
            .with_icon(std::sync::Arc::new(icon)),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "WTAID settings",
        options,
        Box::new(move |_cc| Ok(Box::new(Settings::new(config, config_path)))),
    )
    .map_err(|error| anyhow::anyhow!("cannot start the settings window: {error}"))
}

/// Addresses offered instead of a free text field, so a typo cannot point the
/// overlay at nothing.
const URL_PRESETS: [&str; 2] = [wtaid_config::DEFAULT_URL, "http://localhost:8111"];

struct TestOutcome {
    summary: String,
    aircraft: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overlay,
    Profiles,
    Alerts,
    Settings,
}

struct Settings {
    config: Config,
    config_path: PathBuf,
    tab: Tab,
    message: Option<String>,
    overlay: Option<Child>,
    heartbeat_path: PathBuf,
    test_rx: Option<Receiver<Result<TestOutcome, String>>>,
    test_result: Option<Result<String, String>>,
    last_aircraft: Option<String>,
    fill_aircraft_after_test: bool,
    new_aircraft: String,
    new_aircraft_profile: String,
    /// Editing an address that is not one of the presets.
    custom_url: bool,
    /// Selected text item on the canvas, if any.
    selected_text: Option<usize>,
    /// A "read once" check of a text item, running in the background.
    text_test_rx: Option<Receiver<Result<String, String>>>,
    text_test_result: Option<Result<String, String>>,
    show_rules_help: bool,
    show_condition_help: bool,
    show_formula_help: bool,
    sound: SoundPlayer,
    dirty_at: Option<Instant>,
    config_mtime: Option<SystemTime>,
    profile: Profile,
    profile_path: PathBuf,
    profile_mtime: Option<SystemTime>,
    profiles: Vec<String>,
    new_profile_name: String,
    renaming: Option<String>,
    selected: Vec<usize>,
    selection_path: PathBuf,
    last_check: Instant,
}

impl Settings {
    fn new(config: Config, config_path: PathBuf) -> Self {
        let profile_path = profile_path(&config.overlay.profile);
        let mut profile = Profile::load_or_default(&profile_path);
        if !profile_path.exists() {
            profile.canvas = Canvas::primary_monitor();
            profile.sanitise();
            let _ = profile.save(&profile_path);
        }
        let selection_path = ui_state_path();
        let initial_aircraft_profile = config.overlay.profile.clone();
        let mut selected = UiState::load(&selection_path).selected;
        selected.retain(|index| *index < profile.indicators.len());
        selected.sort_unstable();
        selected.dedup();
        let mut profiles = list_profiles();
        if !profiles.iter().any(|name| name == &config.overlay.profile) {
            profiles.push(config.overlay.profile.clone());
            profiles.sort();
        }
        Self {
            profiles,
            new_profile_name: String::new(),
            renaming: None,
            custom_url: !URL_PRESETS.contains(&config.telemetry.url.as_str()),
            selected_text: None,
            text_test_rx: None,
            text_test_result: None,
            config_mtime: modified(&config_path),
            profile_mtime: modified(&profile_path),
            profile,
            profile_path,
            selected,
            selection_path,
            config,
            config_path,
            tab: Tab::Overlay,
            message: None,
            overlay: None,
            heartbeat_path: heartbeat_path(),
            test_rx: None,
            test_result: None,
            last_aircraft: None,
            fill_aircraft_after_test: false,
            new_aircraft: String::new(),
            new_aircraft_profile: initial_aircraft_profile,
            show_rules_help: false,
            show_condition_help: false,
            show_formula_help: false,
            sound: SoundPlayer::new(),
            dirty_at: None,
            last_check: Instant::now(),
        }
    }

    fn running(&self) -> bool {
        self.overlay.is_some() || heartbeat_is_fresh(&self.heartbeat_path, HEARTBEAT_STALE)
    }

    fn mark_dirty(&mut self) {
        self.dirty_at = Some(Instant::now());
    }

    fn save_selection(&mut self) {
        let state = UiState {
            selected: self.selected.clone(),
        };
        let _ = state.save(&self.selection_path);
    }

    fn refresh_profiles(&mut self) {
        let mut profiles = list_profiles();
        let active = self.config.overlay.profile.clone();
        if !profiles.iter().any(|name| name == &active) {
            profiles.push(active);
            profiles.sort();
        }
        self.profiles = profiles;
    }

    fn switch_profile(&mut self, name: String) {
        if self.dirty_at.is_some() {
            self.save_now();
        }
        let path = profile_path(&name);
        let profile = if path.exists() {
            match Profile::load(&path) {
                Ok(profile) => profile,
                Err(error) => {
                    self.message = Some(tf(
                        "не удалось открыть профиль {name}: {error}",
                        &[("name", name.as_str()), ("error", &error.to_string())],
                    ));
                    return;
                }
            }
        } else {
            let mut profile = Profile {
                canvas: Canvas::primary_monitor(),
                ..Profile::default()
            };
            profile.sanitise();
            if let Err(error) = profile.save(&path) {
                self.message = Some(tf(
                    "не удалось создать профиль {name}: {error}",
                    &[("name", name.as_str()), ("error", &error.to_string())],
                ));
                return;
            }
            profile
        };
        self.profile = profile;
        self.profile_path = path;
        self.profile_mtime = modified(&self.profile_path);
        self.config.overlay.profile = name;
        self.selected.clear();
        self.save_selection();
        self.save_now();
        self.refresh_profiles();
    }

    fn create_profile(&mut self, duplicate: bool) {
        if self.dirty_at.is_some() {
            self.save_now();
        }
        let base = if self.new_profile_name.trim().is_empty() {
            if duplicate {
                format!("{}-copy", self.config.overlay.profile)
            } else {
                "profile".to_string()
            }
        } else {
            self.new_profile_name.clone()
        };
        let name = unique_profile_name(&base);
        let mut profile = if duplicate {
            self.profile.clone()
        } else {
            Profile::default()
        };
        if !duplicate {
            profile.canvas = Canvas::primary_monitor();
            profile.sanitise();
        }
        match profile.save(&profile_path(&name)) {
            Ok(()) => {
                self.new_profile_name.clear();
                self.refresh_profiles();
                self.message = Some(tf("создан профиль {name}", &[("name", name.as_str())]));
                self.switch_profile(name);
            }
            Err(error) => {
                self.message = Some(tf(
                    "не удалось создать профиль: {error}",
                    &[("error", &error.to_string())],
                ))
            }
        }
    }

    fn delete_profile(&mut self) {
        let name = self.config.overlay.profile.clone();
        if self.profiles.len() <= 1 {
            self.message = Some(tr("нельзя удалить единственный профиль").to_string());
            return;
        }
        if self.dirty_at.is_some() {
            self.save_now();
        }
        match fs::remove_file(profile_path(&name)) {
            Ok(()) => {
                self.config
                    .aircraft
                    .profiles
                    .retain(|_, profile| profile != &name);
                self.message = Some(tf("профиль {name} удалён", &[("name", name.as_str())]));
                let remaining = list_profiles();
                self.profiles = remaining;
                if !self.profiles.iter().any(|profile| profile == &name) {
                    if let Some(next) = self.profiles.first().cloned() {
                        // The mapping change is in memory. Clearing the dirty flag
                        // stops switch_profile from saving the deleted profile back
                        // to its old path; the switch itself persists the config.
                        self.dirty_at = None;
                        self.switch_profile(next);
                    }
                } else {
                    self.save_now();
                }
            }
            Err(error) => {
                self.message = Some(tf(
                    "не удалось удалить профиль: {error}",
                    &[("error", &error.to_string())],
                ))
            }
        }
    }

    fn rename_profile(&mut self, new_name: &str) {
        let old = self.config.overlay.profile.clone();
        let new = profile_name(new_name);
        if new == old {
            self.renaming = None;
            return;
        }
        if self.dirty_at.is_some() {
            self.save_now();
        }
        let unique = unique_profile_name(&new);
        let old_path = profile_path(&old);
        let new_path = profile_path(&unique);
        match fs::rename(&old_path, &new_path) {
            Ok(()) => {
                for profile in self.config.aircraft.profiles.values_mut() {
                    if profile == &old {
                        *profile = unique.clone();
                    }
                }
                self.message = Some(tf(
                    "профиль {old} переименован в {unique}",
                    &[("old", old.as_str()), ("unique", unique.as_str())],
                ));
                self.config.overlay.profile = unique;
                self.profile_path = new_path;
                self.profile_mtime = modified(&self.profile_path);
                self.renaming = None;
                self.refresh_profiles();
                self.save_now();
            }
            Err(error) => {
                self.message = Some(tf(
                    "не удалось переименовать профиль: {error}",
                    &[("error", &error.to_string())],
                ))
            }
        }
    }

    fn choose(&mut self, index: usize, additive: bool) {
        if additive {
            if let Some(position) = self.selected.iter().position(|&selected| selected == index) {
                self.selected.remove(position);
            } else {
                self.selected.push(index);
            }
        } else {
            self.selected = vec![index];
        }
        self.selected.sort_unstable();
        self.selected.dedup();
        self.save_selection();
    }

    fn remove_selected(&mut self) {
        let mut indices = self.selected.clone();
        indices.sort_unstable();
        for index in indices.into_iter().rev() {
            self.remove_indicator_at(index);
        }
        self.selected.clear();
        self.save_selection();
        self.mark_dirty();
    }

    /// Remove one indicator and keep alerts that pointed at it working as a
    /// formula over the same value.
    fn remove_indicator_at(&mut self, index: usize) {
        if index >= self.profile.indicators.len() {
            return;
        }
        let source = indicator_source(&self.profile.indicators[index]);
        self.profile.indicators.remove(index);
        for alert in &mut self.profile.alerts {
            match alert.indicator {
                Some(current) if current == index => {
                    let operator = if alert.condition == Condition::Above {
                        ">"
                    } else {
                        "<"
                    };
                    alert.when = format!("{source} {operator} {}", alert.value);
                    alert.indicator = None;
                }
                Some(current) if current > index => {
                    alert.indicator = Some(current - 1);
                }
                _ => {}
            }
        }
    }

    fn flush_save(&mut self) {
        if self
            .dirty_at
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(300))
        {
            self.save_now();
        }
    }

    fn save_now(&mut self) {
        self.config.sanitise();
        self.profile.sanitise();
        let mut errors = Vec::new();
        match self.config.save(&self.config_path) {
            Ok(()) => self.config_mtime = modified(&self.config_path),
            Err(error) => errors.push(format!("{}: {error}", tr("настройки"))),
        }
        match self.profile.save(&self.profile_path) {
            Ok(()) => self.profile_mtime = modified(&self.profile_path),
            Err(error) => errors.push(format!("{}: {error}", tr("профиль"))),
        }
        self.dirty_at = None;
        if !errors.is_empty() {
            let joined = errors.join("; ");
            self.message = Some(tf_pos("не удалось сохранить {}", &[joined.as_str()]));
        }
    }

    fn reload_if_changed(&mut self, ctx: &egui::Context) {
        if self.dirty_at.is_some() || ctx.is_using_pointer() || ctx.wants_keyboard_input() {
            return;
        }
        self.refresh_profiles();
        let config_mtime = modified(&self.config_path);
        let mut active_profile_changed = false;
        if config_mtime != self.config_mtime {
            let fresh = Config::load_or_default(&self.config_path);
            active_profile_changed = fresh.overlay.profile != self.config.overlay.profile;
            let language_changed = fresh.language != self.config.language;
            self.config = fresh;
            self.config_mtime = config_mtime;
            if language_changed {
                crate::i18n::set_language(self.config.language);
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                    tr("WTAID — настройки").to_string(),
                ));
            }
        }

        if active_profile_changed {
            // The overlay can switch profiles on entering an aircraft; follow it
            // instead of keeping the old file open under the new config name.
            self.profile_path = profile_path(&self.config.overlay.profile);
            self.profile = Profile::load_or_default(&self.profile_path);
            self.profile_mtime = modified(&self.profile_path);
            self.selected
                .retain(|index| *index < self.profile.indicators.len());
            self.save_selection();
        } else {
            let profile_mtime = modified(&self.profile_path);
            if profile_mtime != self.profile_mtime {
                self.profile = Profile::load_or_default(&self.profile_path);
                self.profile_mtime = profile_mtime;
                self.selected
                    .retain(|index| *index < self.profile.indicators.len());
                self.save_selection();
            }
        }
    }

    fn poll_child(&mut self) {
        let mut finished = None;
        if let Some(child) = &mut self.overlay {
            match child.try_wait() {
                Ok(Some(status)) => {
                    finished = Some(tf(
                        "оверлей завершился: {status}",
                        &[("status", &status.to_string())],
                    ))
                }
                Ok(None) => {}
                Err(error) => {
                    finished = Some(tf(
                        "не удалось проверить процесс: {error}",
                        &[("error", &error.to_string())],
                    ))
                }
            }
        }
        if let Some(message) = finished {
            self.overlay = None;
            self.message = Some(message);
        }
    }

    fn poll_text_test(&mut self) {
        let Some(receiver) = &self.text_test_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.text_test_result = Some(result);
                self.text_test_rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.text_test_result = Some(Err(tr("проверка прервалась").to_string()));
                self.text_test_rx = None;
            }
        }
    }

    /// Ask the overlay to show the frozen game frame and pick a region.
    fn request_pick(&mut self, index: usize) {
        let Some(item) = self.profile.texts.get(index) else {
            return;
        };
        match wtaid_game::state() {
            None => {
                self.message = Some(tr("War Thunder не запущена").to_string());
                return;
            }
            Some(state) if state.minimized => {
                self.message = Some(tr("разверни окно War Thunder и повтори").to_string());
                return;
            }
            Some(_) => {}
        }
        if wtaid_game::rect().is_none() {
            self.message = Some(tr("окно War Thunder не найдено").to_string());
            return;
        }
        let anchor = if item.anchor.trim().is_empty() {
            item.name.clone()
        } else {
            item.anchor.clone()
        };
        // Save first: the overlay applies the pick to the profile on disk, and
        // it must already contain the item the user is looking at.
        self.save_now();
        // Picking needs the overlay window, but the user should not have to
        // start it manually first.
        if !self.running() {
            self.start_overlay();
            if self.overlay.is_none() && !self.running() {
                return;
            }
        }
        let request = serde_json::json!({
            "profile": self.config.overlay.profile,
            "index": index,
            "anchor": anchor,
        });
        match std::fs::write(wtaid_config::pick_path(), request.to_string()) {
            Ok(()) => {
                self.message = Some(
                    tr("оверлей показывает кадр: обведи цифры, затем подпись. Esc — отмена")
                        .to_string(),
                );
            }
            Err(error) => {
                self.message = Some(tf(
                    "не удалось запросить выбор: {error}",
                    &[("error", &error.to_string())],
                ));
            }
        }
    }

    fn test_text_item(&mut self, index: usize) {
        if self.text_test_rx.is_some() {
            return;
        }
        let Some(item) = self.profile.texts.get(index) else {
            return;
        };
        let Some(tool) = wtaid_tools_path() else {
            self.message =
                Some(tr("нужен wtaid-tools.exe рядом с WTAID.exe (full-сборка)").to_string());
            return;
        };
        let (search, scale, base_scale) = match wtaid_game::rect() {
            Some(rect) => {
                let resolution = item.resolution_scale(rect.height);
                let region = item
                    .scaled_search(rect.width, rect.height)
                    .unwrap_or(item.search);
                (
                    format!("{},{},{},{}", region[0], region[1], region[2], region[3]),
                    item.ocr_scale_at(resolution).to_string(),
                    format!("{resolution:.4}"),
                )
            }
            None => (
                format!(
                    "{},{},{},{}",
                    item.search[0], item.search[1], item.search[2], item.search[3]
                ),
                item.scale.to_string(),
                "1".to_string(),
            ),
        };
        let anchor = item.anchor.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let output = std::process::Command::new(tool)
                .args([
                    "neural",
                    "--anchor",
                    &anchor,
                    "--region",
                    &search,
                    "--scale",
                    &scale,
                    "--base-scale",
                    &base_scale,
                ])
                .output();
            let result = match output {
                Ok(output) if output.status.success() => {
                    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    if text.is_empty() {
                        Err(tr("модель ничего не прочитала").to_string())
                    } else {
                        Ok(text)
                    }
                }
                Ok(output) => Err(String::from_utf8_lossy(&output.stderr).trim().to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = sender.send(result);
        });
        self.text_test_rx = Some(receiver);
        self.text_test_result = None;
    }

    fn poll_test(&mut self) {
        let outcome: Option<Result<TestOutcome, String>> = match &self.test_rx {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(tr("проверка прервалась").to_string())),
            },
            None => return,
        };
        if let Some(result) = outcome {
            match result {
                Ok(outcome) => {
                    self.test_result = Some(Ok(outcome.summary));
                    self.last_aircraft = outcome.aircraft.clone();
                    if self.fill_aircraft_after_test {
                        match outcome.aircraft {
                            Some(aircraft) => {
                                self.new_aircraft = aircraft;
                                self.message = Some(tr("тип самолёта получен").to_string());
                            }
                            None => {
                                self.message = Some(
                                    tr("игрок не в самолёте, тип самолёта неизвестен").to_string(),
                                );
                            }
                        }
                        self.fill_aircraft_after_test = false;
                    }
                }
                Err(error) => {
                    if self.fill_aircraft_after_test {
                        self.message = Some(tf(
                            "не удалось получить тип: {error}",
                            &[("error", &error.to_string())],
                        ));
                        self.fill_aircraft_after_test = false;
                    }
                    self.test_result = Some(Err(error));
                }
            }
            self.test_rx = None;
        }
    }

    fn start_overlay(&mut self) {
        if self.running() {
            self.message = Some(tr("оверлей уже запущен").to_string());
            return;
        }
        let Some(executable) = overlay_executable() else {
            self.message = Some(tr("не найден wtaid-overlay рядом с wtaid").to_string());
            return;
        };
        match Command::new(&executable)
            .arg("--config")
            .arg(&self.config_path)
            .spawn()
        {
            Ok(child) => {
                self.overlay = Some(child);
                self.message = Some(tr("оверлей запущен").to_string());
            }
            Err(error) => {
                self.message = Some(format!(
                    "{} {}: {error}",
                    tr("не удалось запустить"),
                    executable.display()
                ));
            }
        }
    }

    fn stop_overlay(&mut self) {
        if let Some(mut child) = self.overlay.take() {
            let _ = child.kill();
            let _ = child.wait();
            // kill() skips the overlay's Drop, so clear its heartbeat before a
            // restart would mistake it for a live instance.
            let _ = fs::remove_file(&self.heartbeat_path);
            self.message = Some(tr("оверлей остановлен").to_string());
        } else if heartbeat_is_fresh(&self.heartbeat_path, HEARTBEAT_STALE) {
            self.message = Some(
                tr("оверлей запущен отдельно: закрой его горячей клавишей выхода").to_string(),
            );
        } else {
            self.message = Some(tr("оверлей уже остановлен").to_string());
        }
    }

    fn restart_overlay(&mut self) {
        if self.overlay.is_some() {
            self.stop_overlay();
            self.start_overlay();
        }
    }

    fn test_connection(&mut self) {
        let url = self.config.telemetry.url.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut source = HttpSource::with_state(&url, DEFAULT_TIMEOUT);
            let result = match source.poll() {
                Ok(Poll::Data(snapshot)) => {
                    let readout = snapshot.readout();
                    let aircraft = readout.aircraft.clone();
                    let ias = readout.ias_kmh().map_or("—".to_string(), |value| {
                        format!("{value:.0} {}", tr("км/ч"))
                    });
                    let altitude = readout
                        .altitude_m
                        .map_or("—".to_string(), |value| format!("{value:.0} {}", tr("м")));
                    let fuel = readout.fuel_kg.map_or("—".to_string(), |value| {
                        format!("{value:.0} {}", tr("кг"))
                    });
                    let summary = if readout.valid {
                        tf_pos(
                            "связь есть · IAS {} · H {} · топливо {}",
                            &[ias.as_str(), altitude.as_str(), fuel.as_str()],
                        )
                    } else {
                        tr("сервер отвечает, но игрок не в самолёте").to_string()
                    };
                    Ok(TestOutcome { summary, aircraft })
                }
                Ok(Poll::Exhausted) => Err(tr("пустой ответ").to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = sender.send(result);
        });
        self.test_rx = Some(receiver);
        self.test_result = None;
    }

    fn ui(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Overlay, tr("Оверлей"));
                ui.selectable_value(&mut self.tab, Tab::Profiles, tr("Профили"));
                ui.selectable_value(&mut self.tab, Tab::Alerts, tr("Звуки"));
                ui.selectable_value(&mut self.tab, Tab::Settings, tr("Настройки"));
            });
            ui.add_space(6.0);
        });

        let running = self.running();
        let mut save = false;
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                let (dot, colour, text) = if running {
                    ("●", GREEN, tr("оверлей запущен"))
                } else {
                    ("○", GREY, tr("оверлей остановлен"))
                };
                ui.colored_label(colour, format!("{dot} {text}"));
                if let Some(message) = &self.message {
                    ui.separator();
                    ui.add(egui::Label::new(egui::RichText::new(message).size(12.0)).truncate());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("Сохранить")).clicked() {
                        save = true;
                    }
                    ui.label(
                        egui::RichText::new(self.config_path.display().to_string())
                            .size(10.0)
                            .color(GREY),
                    );
                });
            });
            ui.add_space(3.0);
        });
        if save {
            self.save_now();
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                Tab::Overlay => self.overlay_tab(ui),
                Tab::Profiles => self.profiles_tab(ui),
                Tab::Alerts => self.alerts_tab(ui),
                Tab::Settings => self.settings_tab(ui),
            });
        });
    }

    fn overlay_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr("Оверлей"));
        ui.label(
            egui::RichText::new(tr(
                "HUD — отдельный процесс: закрытие этого окна останавливает оверлей, \
                 запущенный кнопкой ниже.",
            ))
            .color(GREY),
        );
        ui.add_space(8.0);

        let running = self.running();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new(tr("Запустить")))
                .clicked()
            {
                self.start_overlay();
            }
            if ui
                .add_enabled(self.overlay.is_some(), egui::Button::new(tr("Остановить")))
                .clicked()
            {
                self.stop_overlay();
            }
            if ui
                .add_enabled(
                    self.overlay.is_some(),
                    egui::Button::new(tr("Перезапустить")),
                )
                .clicked()
            {
                self.restart_overlay();
            }
            if running && self.overlay.is_none() {
                ui.label(egui::RichText::new(tr("запущен отдельно")).color(GREY));
            }
        });
        ui.add_space(10.0);

        if ui
            .checkbox(&mut self.config.overlay.visible, tr("Показывать HUD"))
            .changed()
        {
            self.mark_dirty();
        }
        if ui
            .checkbox(
                &mut self.config.overlay.click_through,
                tr("Мышь проходит сквозь оверлей"),
            )
            .changed()
        {
            self.mark_dirty();
        }
        if ui
            .checkbox(
                &mut self.config.overlay.hide_in_hangar,
                tr("Скрывать вне самолёта"),
            )
            .changed()
        {
            self.mark_dirty();
        }
        if ui
            .checkbox(
                &mut self.config.overlay.hide_when_minimized,
                tr("Скрывать, когда игра не в фокусе"),
            )
            .changed()
        {
            self.mark_dirty();
        }

        ui.add_space(6.0);

        if ui.button(tr("Сбросить позицию")).clicked() {
            let state = WindowState {
                position: Some([24.0, 24.0]),
            };
            match state.save(&window_state_path()) {
                Ok(()) => self.message = Some(tr("позиция сброшена").to_string()),
                Err(error) => {
                    self.message = Some(tf(
                        "не удалось сохранить позицию: {error}",
                        &[("error", &error.to_string())],
                    ));
                }
            }
        }

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(egui::RichText::new(tr("Глобальные горячие клавиши")).strong());
        ui.add_space(4.0);

        if ui
            .checkbox(
                &mut self.config.hotkeys.enabled,
                tr("Включить горячие клавиши"),
            )
            .changed()
        {
            self.mark_dirty();
        }

        ui.add_enabled_ui(self.config.hotkeys.enabled, |ui| {
            let previous = self.config.hotkeys.modifiers;
            ui.horizontal(|ui| {
                ui.label(tr("Модификаторы"));
                egui::ComboBox::from_id_salt("hotkey_modifiers")
                    .selected_text(match self.config.hotkeys.modifiers {
                        HotkeyModifiers::AltShift => "Alt+Shift",
                        HotkeyModifiers::CtrlAlt => "Ctrl+Alt",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.config.hotkeys.modifiers,
                            HotkeyModifiers::AltShift,
                            "Alt+Shift",
                        );
                        ui.selectable_value(
                            &mut self.config.hotkeys.modifiers,
                            HotkeyModifiers::CtrlAlt,
                            "Ctrl+Alt",
                        );
                    });
            });
            if previous != self.config.hotkeys.modifiers {
                self.mark_dirty();
            }
            if ui
                .add(
                    egui::Slider::new(&mut self.config.hotkeys.move_step, 1.0..=8.0)
                        .text(tr("Шаг перемещения, точек за кадр")),
                )
                .changed()
            {
                self.mark_dirty();
            }
        });

        if self.config.hotkeys.enabled {
            let chord = match self.config.hotkeys.modifiers {
                HotkeyModifiers::AltShift => "Alt+Shift",
                HotkeyModifiers::CtrlAlt => "Ctrl+Alt",
            };
            ui.label(
                egui::RichText::new(tf(
                    "{chord}+стрелки — двигать выбранные индикаторы (без выделения — все) · \
                     {chord}+H — скрыть/показать · {chord}+R — сброс окна · {chord}+Q — выход",
                    &[("chord", chord)],
                ))
                .color(GREY),
            );
            ui.label(
                egui::RichText::new(tr(
                    "Если Alt+Shift переключает раскладку Windows, выбери Ctrl+Alt.",
                ))
                .color(GREY),
            );
        } else {
            ui.label(egui::RichText::new(tr("Горячие клавиши отключены.")).color(GREY));
        }
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr("Настройки"));
        ui.label(
            egui::RichText::new(
                tr("Адрес и частоту опроса оверлей читает при запуске; частота обновления HUD применяется сразу."),
            )
            .color(GREY),
        );
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(tr("Язык"));
            let previous = self.config.language;
            egui::ComboBox::from_id_salt("ui-language")
                .selected_text(match self.config.language {
                    Language::Russian => tr("Русский"),
                    Language::English => "English",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.config.language,
                        Language::Russian,
                        tr("Русский"),
                    );
                    ui.selectable_value(&mut self.config.language, Language::English, "English");
                });
            if self.config.language != previous {
                crate::i18n::set_language(self.config.language);
                self.mark_dirty();
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(
                    tr("WTAID — настройки").to_string(),
                ));
                ui.ctx().request_repaint();
            }
        });
        ui.separator();

        ui.horizontal(|ui| {
            ui.label(tr("Адрес"));
            let selected = if self.custom_url {
                tr("Свой адрес…").to_string()
            } else {
                self.config.telemetry.url.clone()
            };
            egui::ComboBox::from_id_salt("telemetry_url")
                .selected_text(selected)
                .width(280.0)
                .show_ui(ui, |ui| {
                    for preset in URL_PRESETS {
                        if ui
                            .selectable_value(
                                &mut self.config.telemetry.url,
                                preset.to_string(),
                                preset,
                            )
                            .changed()
                        {
                            self.custom_url = false;
                            self.mark_dirty();
                        }
                    }
                    if ui
                        .selectable_value(&mut self.custom_url, true, tr("Свой адрес…"))
                        .changed()
                    {
                        self.mark_dirty();
                    }
                });
        });
        if self.custom_url {
            ui.horizontal(|ui| {
                ui.label("URL");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.config.telemetry.url)
                            .desired_width(340.0)
                            .hint_text(wtaid_config::DEFAULT_URL),
                    )
                    .changed()
                {
                    self.mark_dirty();
                }
            });
        }
        if ui
            .add(
                egui::Slider::new(&mut self.config.telemetry.poll_hz, 1.0..=60.0)
                    .text(tr("Частота опроса, Гц")),
            )
            .changed()
        {
            self.mark_dirty();
        }
        if ui
            .add(
                egui::Slider::new(&mut self.config.overlay.refresh_hz, 10.0..=120.0)
                    .text(tr("Обновление HUD, Гц")),
            )
            .changed()
        {
            self.mark_dirty();
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.test_rx.is_none(),
                    egui::Button::new(tr("Проверить связь")),
                )
                .clicked()
            {
                self.test_connection();
            }
            if self.test_rx.is_some() {
                ui.spinner();
                ui.label(tr("проверяю…"));
            }
        });
        if let Some(result) = &self.test_result {
            match result {
                Ok(text) => {
                    ui.colored_label(GREEN, text);
                }
                Err(text) => {
                    ui.colored_label(RED, format!("{}: {text}", tr("ошибка")));
                }
            }
        }
    }

    fn profiles_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr("Профили"));
        ui.label(
            egui::RichText::new(tr(
                "Перетаскивай блоки на холсте или двигай выделенные стрелками. Ctrl+клик \
                 выбирает несколько индикаторов. Без выделения стрелки оверлея двигают все.",
            ))
            .color(GREY),
        );
        ui.add_space(6.0);

        let mut chosen_profile = None;
        let mut delete_profile = false;
        let mut start_rename = false;
        let mut rename_to = None;
        let mut cancel_rename = false;
        let mut create_new = false;
        let mut duplicate_profile = false;

        ui.horizontal(|ui| {
            ui.label(tr("Профиль"));
            egui::ComboBox::from_id_salt("active-profile")
                .selected_text(self.config.overlay.profile.clone())
                .show_ui(ui, |ui| {
                    for name in &self.profiles {
                        if ui
                            .selectable_label(self.config.overlay.profile == *name, name.clone())
                            .clicked()
                        {
                            chosen_profile = Some(name.clone());
                        }
                    }
                });
            if ui.button(tr("Переименовать")).clicked() {
                start_rename = true;
            }
            if ui.button(tr("Удалить профиль")).clicked() {
                delete_profile = true;
            }
        });

        if let Some(name) = &mut self.renaming {
            ui.horizontal(|ui| {
                ui.label(tr("Новое имя"));
                ui.add(egui::TextEdit::singleline(name).desired_width(160.0));
                if ui.button(tr("Сохранить имя")).clicked() {
                    rename_to = Some(name.clone());
                }
                if ui.button(tr("Отмена")).clicked() {
                    cancel_rename = true;
                }
            });
        }

        ui.horizontal(|ui| {
            ui.label(tr("Новый профиль"));
            ui.add(
                egui::TextEdit::singleline(&mut self.new_profile_name)
                    .desired_width(150.0)
                    .hint_text(tr("имя")),
            );
            if ui.button(tr("Создать")).clicked() {
                create_new = true;
            }
            if ui.button(tr("Дублировать текущий")).clicked() {
                duplicate_profile = true;
            }
        });

        if let Some(name) = chosen_profile {
            self.switch_profile(name);
        }
        if start_rename {
            self.renaming = Some(self.config.overlay.profile.clone());
        }
        if let Some(name) = rename_to {
            self.rename_profile(&name);
        }
        if cancel_rename {
            self.renaming = None;
        }
        if delete_profile {
            self.delete_profile();
        }
        if create_new {
            self.create_profile(false);
        }
        if duplicate_profile {
            self.create_profile(true);
        }

        ui.separator();
        ui.add_space(4.0);
        ui.label(egui::RichText::new(tr("Профили по самолётам")).strong());
        if ui
            .checkbox(
                &mut self.config.aircraft.enabled,
                tr("Переключать профиль при входе в самолёт"),
            )
            .changed()
        {
            self.mark_dirty();
        }
        ui.label(
            egui::RichText::new(
                tr("Опционально. Тип самолёта — поле type из /indicators, например f_16a_block_15_adf."),
            )
            .color(GREY),
        );

        let profiles = self.profiles.clone();
        if self.config.aircraft.enabled {
            ui.horizontal(|ui| {
                ui.label(tr("Стандартный профиль"));
                let selected = if self.config.aircraft.default_profile.is_empty() {
                    tr("не менять").to_string()
                } else {
                    self.config.aircraft.default_profile.clone()
                };
                egui::ComboBox::from_id_salt("aircraft-default-profile")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(
                                &mut self.config.aircraft.default_profile,
                                String::new(),
                                tr("не менять"),
                            )
                            .changed()
                        {
                            self.mark_dirty();
                        }
                        for name in &profiles {
                            if ui
                                .selectable_value(
                                    &mut self.config.aircraft.default_profile,
                                    name.clone(),
                                    name.clone(),
                                )
                                .changed()
                            {
                                self.mark_dirty();
                            }
                        }
                    });
            });
            ui.label(
                egui::RichText::new(tr(
                    "Используется, когда для типа самолёта нет отдельного профиля. \
                     «Не менять» оставляет текущий профиль.",
                ))
                .color(GREY),
            );
        }

        let mappings: Vec<(String, String)> = self
            .config
            .aircraft
            .profiles
            .iter()
            .map(|(aircraft, profile)| (aircraft.clone(), profile.clone()))
            .collect();
        let mut change_mapping = None;
        let mut remove_mapping = None;
        for (aircraft, profile) in mappings {
            ui.horizontal(|ui| {
                ui.monospace(&aircraft);
                let mut selected = profile.clone();
                egui::ComboBox::from_id_salt(("aircraft-profile", aircraft.clone()))
                    .selected_text(selected.clone())
                    .show_ui(ui, |ui| {
                        for name in &profiles {
                            if ui
                                .selectable_label(selected == *name, name.clone())
                                .clicked()
                            {
                                selected = name.clone();
                            }
                        }
                    });
                if selected != profile {
                    change_mapping = Some((aircraft.clone(), selected));
                }
                if ui.small_button("×").clicked() {
                    remove_mapping = Some(aircraft.clone());
                }
            });
        }
        if let Some((aircraft, profile)) = change_mapping {
            self.config.aircraft.profiles.insert(aircraft, profile);
            self.mark_dirty();
        }
        if let Some(aircraft) = remove_mapping {
            self.config.aircraft.profiles.remove(&aircraft);
            self.mark_dirty();
        }

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_aircraft)
                    .desired_width(190.0)
                    .hint_text(tr("тип самолёта")),
            );
            if ui
                .add_enabled(
                    !self.fill_aircraft_after_test,
                    egui::Button::new(tr("Взять текущий")),
                )
                .clicked()
            {
                self.fill_aircraft_after_test = true;
                if self.test_rx.is_none() {
                    self.test_connection();
                }
            }
            if self.fill_aircraft_after_test {
                ui.spinner();
                ui.label(tr("получаю тип…"));
            }
            egui::ComboBox::from_id_salt("new-aircraft-profile")
                .selected_text(self.new_aircraft_profile.clone())
                .show_ui(ui, |ui| {
                    for name in &profiles {
                        if ui
                            .selectable_label(self.new_aircraft_profile == *name, name.clone())
                            .clicked()
                        {
                            self.new_aircraft_profile = name.clone();
                        }
                    }
                });
            if ui.button(tr("Добавить")).clicked() {
                let aircraft = self.new_aircraft.trim().to_string();
                if aircraft.is_empty() {
                    self.message = Some(tr("введи тип самолёта").to_string());
                } else {
                    self.config
                        .aircraft
                        .profiles
                        .insert(aircraft, self.new_aircraft_profile.clone());
                    self.new_aircraft.clear();
                    self.mark_dirty();
                }
            }
        });

        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(tr("Холст"));
            let width = ui.add(
                egui::DragValue::new(&mut self.profile.canvas.width)
                    .range(100.0..=8192.0)
                    .speed(1.0)
                    .prefix(tr("ширина ")),
            );
            let height = ui.add(
                egui::DragValue::new(&mut self.profile.canvas.height)
                    .range(100.0..=8192.0)
                    .speed(1.0)
                    .prefix(tr("высота ")),
            );
            if width.changed() || height.changed() {
                self.profile.sanitise();
                self.mark_dirty();
            }
            if ui.button(tr("По размеру монитора")).clicked() {
                self.fit_canvas_to_monitor();
            }
        });
        ui.add_space(6.0);

        self.profile_preview(ui);
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            if ui.button(tr("Добавить индикатор")).clicked() {
                self.add_indicator();
            }
            if ui
                .add_enabled(
                    !self.selected.is_empty(),
                    egui::Button::new(tr("Удалить выбранные")),
                )
                .clicked()
            {
                self.remove_selected();
            }
            if !self.selected.is_empty() && ui.button(tr("Снять выделение")).clicked()
            {
                self.selected.clear();
                self.save_selection();
            }
            if !self.selected.is_empty() {
                ui.label(
                    egui::RichText::new(format!("{}: {}", tr("выбрано"), self.selected.len()))
                        .color(GREY),
                );
            }
        });

        ui.add_space(4.0);
        self.indicator_list(ui);
        self.indicator_editor(ui);
        self.texts_editor(ui);
    }

    fn texts_editor(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(egui::RichText::new(tr("Текстовые индикаторы")).strong());
        ui.label(
            egui::RichText::new(tr(
                "«Выбрать в игре» показывает замороженный кадр игры: обведи цифры, затем \
                 подпись — оверлей сам сохранит область поиска и якорь. «Проверить чтение» \
                 показывает, что видит модель.",
            ))
            .color(GREY),
        );

        let mut dirty = false;
        let mut remove = None;
        let mut test_requested = None;
        let mut pick_requested = None;
        for index in 0..self.profile.texts.len() {
            let item = &mut self.profile.texts[index];
            let mut changed = false;
            egui::CollapsingHeader::new(format!("{}  ·  {}", item.name, item.anchor))
                .id_salt(("text-item", index))
                .default_open(index == 0 || self.selected_text == Some(index))
                .show(ui, |ui| {
                    egui::Grid::new(("text-grid", index))
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(tr("Показывать"));
                            changed |= ui.checkbox(&mut item.visible, "").changed();
                            ui.end_row();

                            ui.label(tr("Имя"));
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut item.name).desired_width(160.0),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(tr("Якорь"));
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut item.anchor)
                                        .desired_width(160.0)
                                        .hint_text("flare"),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(tr("Область поиска"));
                            ui.horizontal(|ui| {
                                for (position, label) in
                                    ["x", "y", tr("ш"), tr("в")].iter().enumerate()
                                {
                                    changed |= ui
                                        .add(
                                            egui::DragValue::new(&mut item.search[position])
                                                .prefix(format!("{label} ")),
                                        )
                                        .changed();
                                }
                            });
                            ui.end_row();

                            ui.label(tr("Масштаб OCR"))
                                .on_hover_text(tr(OCR_SCALE_HELP));
                            changed |= ui
                                .add(egui::Slider::new(&mut item.scale, 1..=4))
                                .on_hover_text(tr(OCR_SCALE_HELP))
                                .changed();
                            ui.end_row();

                            ui.label(tr("Позиция"));
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut item.x)
                                            .speed(1.0)
                                            .max_decimals(0)
                                            .prefix("x "),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut item.y)
                                            .speed(1.0)
                                            .max_decimals(0)
                                            .prefix("y "),
                                    )
                                    .changed();
                                item.x = item.x.round();
                                item.y = item.y.round();
                            });
                            ui.end_row();

                            ui.label(tr("Размер"));
                            changed |= ui
                                .add(egui::Slider::new(&mut item.size, 8.0..=80.0))
                                .changed();
                            ui.end_row();

                            ui.label(tr("Префикс"));
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut item.prefix)
                                        .desired_width(90.0),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(tr("Суффикс"));
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut item.suffix)
                                        .desired_width(90.0),
                                )
                                .changed();
                            ui.end_row();
                        });
                    ui.horizontal(|ui| {
                        if ui.button(tr("Выбрать в игре")).clicked() {
                            pick_requested = Some(index);
                        }
                        if ui
                            .add_enabled(
                                self.text_test_rx.is_none(),
                                egui::Button::new(tr("Проверить чтение")),
                            )
                            .clicked()
                        {
                            test_requested = Some(index);
                        }
                        if self.text_test_rx.is_some() {
                            ui.spinner();
                            ui.label(tr("читаю…"));
                        }
                        if ui.small_button(tr("Удалить")).clicked() {
                            remove = Some(index);
                        }
                    });
                });
            dirty |= changed;
        }
        if let Some(result) = &self.text_test_result {
            match result {
                Ok(text) => {
                    ui.colored_label(GREEN, format!("{}: {text}", tr("прочитано")));
                }
                Err(error) => {
                    ui.colored_label(RED, format!("{}: {error}", tr("ошибка")));
                }
            }
        }
        if let Some(index) = remove {
            self.profile.texts.remove(index);
            dirty = true;
        }
        if let Some(index) = test_requested {
            self.test_text_item(index);
        }
        if let Some(index) = pick_requested {
            self.request_pick(index);
        }
        if ui.button(tr("Добавить текст")).clicked() {
            self.profile.texts.push(TextItem::default());
            dirty = true;
        }
        if dirty {
            self.mark_dirty();
        }
    }

    fn profile_preview(&mut self, ui: &mut egui::Ui) {
        let canvas_width = self.profile.canvas.width.max(100.0);
        let canvas_height = self.profile.canvas.height.max(100.0);
        let available = ui.available_width().clamp(240.0, 680.0);
        let scale = (available / canvas_width)
            .min(300.0 / canvas_height)
            .clamp(0.02, 1.0);
        let preview_size = egui::vec2(canvas_width * scale, canvas_height * scale);
        let (rect, _) = ui.allocate_exact_size(preview_size, egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            egui::CornerRadius::same(6),
            egui::Color32::from_rgba_premultiplied(10, 10, 10, 140),
        );
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(6),
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(80)),
            egui::StrokeKind::Inside,
        );

        let additive = ui.input(|input| input.modifiers.command || input.modifiers.shift);
        let mut clicked: Option<(usize, bool)> = None;
        let mut drag_started: Option<(usize, bool)> = None;
        let mut dragged: Option<(usize, egui::Vec2)> = None;

        for (index, indicator) in self.profile.indicators.iter().enumerate() {
            let min = rect.min + egui::vec2(indicator.x, indicator.y) * scale;
            let block = egui::Rect::from_min_size(
                min,
                egui::vec2(indicator.width + 48.0, indicator.block_height()) * scale,
            );
            let response = ui.interact(
                block,
                egui::Id::new(("indicator-preview", index)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() {
                clicked = Some((index, additive));
            }
            if response.drag_started() {
                drag_started = Some((index, additive));
            }
            if response.dragged() {
                dragged = Some((index, response.drag_delta() / scale));
            }

            let is_selected = self.selected.contains(&index);
            painter.rect_filled(
                block,
                egui::CornerRadius::same(3),
                if is_selected {
                    egui::Color32::from_rgba_premultiplied(50, 90, 140, 190)
                } else {
                    egui::Color32::from_rgba_premultiplied(25, 25, 25, 170)
                },
            );
            painter.rect_stroke(
                block,
                egui::CornerRadius::same(3),
                egui::Stroke::new(
                    1.0_f32,
                    if is_selected {
                        egui::Color32::from_rgb(120, 180, 255)
                    } else {
                        egui::Color32::from_gray(70)
                    },
                ),
                egui::StrokeKind::Inside,
            );

            let font_size = (indicator.size * scale).clamp(7.0, 18.0);
            painter.text(
                egui::pos2(block.left() + 3.0, block.center().y),
                egui::Align2::LEFT_CENTER,
                indicator.label(),
                egui::FontId::proportional(font_size),
                egui::Color32::from_gray(215),
            );
            let sample = sample_value(indicator);
            let value = sample
                .map(|value| indicator.format(value))
                .unwrap_or_else(|| "—".to_string());
            let colour = preview_color(indicator, sample);
            painter.text(
                egui::pos2(block.right() - 3.0, block.center().y),
                egui::Align2::RIGHT_CENTER,
                value,
                egui::FontId::monospace(font_size),
                colour,
            );
        }

        let mut text_clicked: Option<usize> = None;
        let mut text_dragged: Option<(usize, egui::Vec2)> = None;
        for (index, item) in self.profile.texts.iter().enumerate() {
            if !item.visible {
                continue;
            }
            let sample = if item.prefix.is_empty() && item.suffix.is_empty() {
                item.name.clone()
            } else {
                format!("{}{}", item.prefix, item.suffix).trim().to_string()
            };
            let width = (sample.chars().count() as f32 * item.size * 0.62).max(36.0) + 14.0;
            let min = rect.min + egui::vec2(item.x, item.y) * scale;
            let block = egui::Rect::from_min_size(min, egui::vec2(width, item.size * 1.5) * scale);
            let response = ui.interact(
                block,
                egui::Id::new(("text-preview", index)),
                egui::Sense::click_and_drag(),
            );
            if response.clicked() {
                text_clicked = Some(index);
            }
            if response.dragged() {
                text_dragged = Some((index, response.drag_delta() / scale));
            }
            let selected = self.selected_text == Some(index);
            painter.rect_filled(
                block,
                egui::CornerRadius::same(3),
                if selected {
                    egui::Color32::from_rgba_premultiplied(40, 110, 100, 190)
                } else {
                    egui::Color32::from_rgba_premultiplied(15, 35, 32, 170)
                },
            );
            painter.rect_stroke(
                block,
                egui::CornerRadius::same(3),
                egui::Stroke::new(
                    1.0_f32,
                    if selected {
                        egui::Color32::from_rgb(120, 230, 210)
                    } else {
                        egui::Color32::from_gray(70)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            painter.text(
                egui::pos2(block.left() + 6.0, block.center().y),
                egui::Align2::LEFT_CENTER,
                &sample,
                egui::FontId::proportional((item.size * scale).clamp(7.0, 18.0)),
                egui::Color32::from_gray(245),
            );
        }

        // A click on a text item wins over the indicator under it.
        if text_clicked.is_some() || text_dragged.is_some() {
            clicked = None;
            drag_started = None;
            dragged = None;
        }

        if let Some((index, additive)) = clicked {
            self.selected_text = None;
            self.choose(index, additive);
        }
        if let Some((index, additive)) = drag_started {
            if !self.selected.contains(&index) {
                self.choose(index, additive);
            }
        }
        if let Some((index, delta)) = dragged {
            if !self.selected.contains(&index) {
                self.choose(index, false);
            }
            let targets = self.selected.clone();
            let canvas_width = self.profile.canvas.width;
            let canvas_height = self.profile.canvas.height;
            for index in targets {
                if let Some(indicator) = self.profile.indicators.get_mut(index) {
                    indicator.x = (indicator.x + delta.x).clamp(0.0, (canvas_width - 8.0).max(0.0));
                    indicator.y =
                        (indicator.y + delta.y).clamp(0.0, (canvas_height - 8.0).max(0.0));
                }
            }
            self.mark_dirty();
        }
        if let Some(index) = text_clicked {
            self.selected_text = Some(index);
            self.selected.clear();
        }
        if let Some((index, delta)) = text_dragged {
            let canvas_width = self.profile.canvas.width;
            let canvas_height = self.profile.canvas.height;
            if let Some(item) = self.profile.texts.get_mut(index) {
                item.x = (item.x + delta.x).clamp(0.0, (canvas_width - 8.0).max(0.0));
                item.y = (item.y + delta.y).clamp(0.0, (canvas_height - 8.0).max(0.0));
            }
            self.selected_text = Some(index);
            self.mark_dirty();
        }
    }

    fn indicator_list(&mut self, ui: &mut egui::Ui) {
        if self.profile.indicators.is_empty() {
            ui.label(egui::RichText::new(tr("Пока ни одного индикатора.")).color(GREY));
            return;
        }
        let additive = ui.input(|input| input.modifiers.command || input.modifiers.shift);
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .max_height(90.0)
            .show(ui, |ui| {
                for (index, indicator) in self.profile.indicators.iter().enumerate() {
                    let text = format!(
                        "{:<8} x {:<6.0} y {:<6.0}",
                        display_label(indicator),
                        indicator.x,
                        indicator.y
                    );
                    if ui
                        .selectable_label(self.selected.contains(&index), text)
                        .clicked()
                    {
                        chosen = Some((index, additive));
                    }
                }
            });
        if let Some((index, additive)) = chosen {
            self.choose(index, additive);
        }
    }

    fn indicator_editor(&mut self, ui: &mut egui::Ui) {
        let count = self.profile.indicators.len();
        self.selected.retain(|index| *index < count);
        if self.selected.is_empty() {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "Выбери индикатор на холсте или в списке. Ctrl+клик добавляет к выбору.",
                ))
                .color(GREY),
            );
            return;
        }

        if self.selected.len() == 1 {
            self.single_indicator_editor(ui, self.selected[0]);
        } else {
            self.multi_indicator_editor(ui);
        }
    }

    fn single_indicator_editor(&mut self, ui: &mut egui::Ui, index: usize) {
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(egui::RichText::new(tr("Выбранный индикатор")).strong());

        let canvas_width = self.profile.canvas.width;
        let canvas_height = self.profile.canvas.height;
        let mut changed = false;
        let mut toggle_help = false;

        egui::Grid::new("indicator-editor")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let indicator = &mut self.profile.indicators[index];

                ui.label(tr("Источник"));
                let mut formula = indicator.expression.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut formula, tr("формула")).changed() {
                        if formula {
                            indicator.expression =
                                Some(field_variable(indicator.field, indicator.engine));
                            if indicator.label.is_none() {
                                indicator.label =
                                    Some(if indicator.field.is_engine() && indicator.engine > 1 {
                                        format!("{} {}", indicator.field.label(), indicator.engine)
                                    } else {
                                        indicator.field.label().to_string()
                                    });
                            }
                            if indicator.unit.is_none() {
                                indicator.unit = Some(indicator.field.unit().to_string());
                            }
                            if indicator.decimals.is_none() {
                                indicator.decimals = Some(indicator.field.decimals());
                            }
                        } else {
                            indicator.expression = None;
                        }
                        changed = true;
                    }
                    if ui.button("?").on_hover_text(tr(FORMULA_HELP)).clicked() {
                        toggle_help = true;
                    }
                });
                ui.end_row();

                if indicator.expression.is_some() {
                    let original = indicator.expression.clone().unwrap_or_default();
                    let mut text = original.clone();
                    ui.label("");
                    ui.vertical(|ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut text)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .hint_text("(tas_kmh - ias_kmh) / 3.6"),
                        );
                        match Expression::parse(&text) {
                            Ok(expression) => {
                                let variables = expression.variables().join(", ");
                                ui.label(
                                    egui::RichText::new(format!("{}: {variables}", tr("Переменные")))
                                        .color(GREY),
                                );
                                let sample =
                                    expression.eval(&|name| Field::sample_by_name(name));
                                ui.label(
                                    egui::RichText::new(match sample {
                                        Some(value) => {
                                            format!("{}: {}", tr("Пример"), indicator.format(value))
                                        }
                                        None => tr("Пример: —").to_string(),
                                    })
                                    .color(GREY),
                                );
                            }
                            Err(error) => {
                                ui.colored_label(RED, format!("{}: {error}", tr("Ошибка")));
                            }
                        }

                        let mut insert = None;
                        egui::CollapsingHeader::new(tr("Вставить переменную")).show(ui, |ui| {
                            egui::Grid::new("expression-variables")
                                .num_columns(3)
                                .spacing([12.0, 2.0])
                                .show(ui, |ui| {
                                    for (position, field) in Field::ALL.iter().enumerate() {
                                        if ui.small_button(field.name()).clicked() {
                                            insert = Some(field.name());
                                        }
                                        if position % 3 == 2 {
                                            ui.end_row();
                                        }
                                    }
                                    if Field::ALL.len() % 3 != 0 {
                                        ui.end_row();
                                    }
                                });
                            ui.label(
                                egui::RichText::new(
                                    tr("Двигатель: добавь _2 … _8, например rpm_2 или oil_temperature_c_3"),
                                )
                                .color(GREY)
                                .size(11.0),
                            );
                        });
                        if let Some(name) = insert {
                            if !text.is_empty() && !text.ends_with(' ') {
                                text.push(' ');
                            }
                            text.push_str(name);
                        }
                    });
                    if text != original {
                        indicator.expression = Some(text);
                        changed = true;
                    }
                    ui.end_row();
                }

                if indicator.expression.is_none() {
                    ui.label(tr("Поле"));
                    egui::ComboBox::from_id_salt("indicator-field")
                        .width(380.0)
                        .selected_text(field_choice(indicator.field))
                        .show_ui(ui, |ui| {
                            for field in Field::ALL {
                                if ui
                                    .selectable_value(
                                        &mut indicator.field,
                                        *field,
                                        field_choice(*field),
                                    )
                                    .clicked()
                                {
                                    indicator.label = None;
                                    indicator.unit = None;
                                    indicator.decimals = None;
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();

                    if indicator.field.is_engine() {
                        ui.label(tr("Двигатель"));
                        ui.horizontal(|ui| {
                            let mut engine = i32::from(indicator.engine);
                            if ui
                                .add(
                                    egui::DragValue::new(&mut engine)
                                        .range(1..=i32::from(wtaid_hud::MAX_ENGINES)),
                                )
                                .changed()
                            {
                                indicator.engine = u8::try_from(engine)
                                    .unwrap_or(1)
                                    .clamp(1, wtaid_hud::MAX_ENGINES);
                                changed = true;
                            }
                            ui.label(egui::RichText::new(tr("1 = первый двигатель")).color(GREY));
                        });
                        ui.end_row();
                    }
                }

                ui.label(tr("Подпись"));
                let mut label = indicator.label();
                if ui
                    .add(egui::TextEdit::singleline(&mut label).desired_width(140.0))
                    .changed()
                {
                    indicator.label = Some(label);
                    changed = true;
                }
                ui.end_row();

                ui.label(tr("Единица"));
                let mut unit = indicator
                    .unit
                    .clone()
                    .unwrap_or_else(|| indicator.field.unit().to_string());
                if ui
                    .add(egui::TextEdit::singleline(&mut unit).desired_width(100.0))
                    .changed()
                {
                    indicator.unit = Some(unit);
                    changed = true;
                }
                ui.end_row();

                ui.label(tr("Знаков после запятой"));
                let mut decimals = indicator
                    .decimals
                    .unwrap_or_else(|| indicator.field.decimals());
                if ui
                    .add(egui::DragValue::new(&mut decimals).range(0..=4))
                    .changed()
                {
                    indicator.decimals = Some(decimals);
                    changed = true;
                }
                ui.end_row();

                ui.label(tr("Сглаживание"));
                let mut smoothing = indicator.smoothing_ms.unwrap_or(0);
                if ui
                    .add(
                        egui::DragValue::new(&mut smoothing)
                            .range(0..=5000)
                            .speed(10.0)
                            .suffix(tr(" мс")),
                    )
                    .on_hover_text(
                        tr("0 — без сглаживания; 300–600 мс убирает дрожание Ny/Vy/AoA, \
                         но добавляет задержку"),
                    )
                    .changed()
                {
                    indicator.smoothing_ms = if smoothing == 0 {
                        None
                    } else {
                        Some(smoothing)
                    };
                    changed = true;
                }
                ui.end_row();

                ui.label(tr("Размер и ширина"));
                ui.horizontal(|ui| {
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut indicator.size)
                                .range(8.0..=96.0)
                                .speed(0.5)
                                .prefix(tr("шрифт ")),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut indicator.width)
                                .range(20.0..=1000.0)
                                .prefix(tr("ширина ")),
                        )
                        .changed();
                });
                ui.end_row();

                ui.label(tr("Позиция"));
                ui.horizontal(|ui| {
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut indicator.x)
                                .range(0.0..=canvas_width)
                                .speed(1.0)
                                .max_decimals(0)
                                .prefix("x "),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut indicator.y)
                                .range(0.0..=canvas_height)
                                .speed(1.0)
                                .max_decimals(0)
                                .prefix("y "),
                        )
                        .changed();
                                    indicator.x = indicator.x.round();
                    indicator.y = indicator.y.round();
                });
                ui.end_row();
            });

        if toggle_help {
            self.show_formula_help = !self.show_formula_help;
        }
        if self.show_formula_help {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(tr(FORMULA_HELP)).size(11.0)).wrap());
            });
        }

        if let Some(indicator) = self.profile.indicators.get_mut(index) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(tr("Цвет значения"));
                let mut rgb = indicator
                    .color
                    .as_deref()
                    .and_then(parse_color)
                    .unwrap_or([245, 245, 245]);
                if ui.color_edit_button_srgb(&mut rgb).changed() {
                    indicator.color = Some(format_color(rgb));
                    changed = true;
                }
                if ui.small_button(tr("по умолчанию")).clicked() {
                    indicator.color = None;
                    changed = true;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("Пороги: первое совпадение задаёт цвет значения"))
                        .strong(),
                );
                if ui.button("?").on_hover_text(tr(CONDITION_HELP)).clicked() {
                    self.show_rules_help = !self.show_rules_help;
                }
            });
            if self.show_rules_help {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(tr(CONDITION_HELP)).size(11.0)).wrap(),
                    );
                });
            }
            let mut remove_rule = None;
            let field_name = Field::name(indicator.field);
            for (rule_index, rule) in indicator.rules.iter_mut().enumerate() {
                let mut row_changed = false;
                ui.horizontal(|ui| {
                    let mut formula = rule.when.is_some();
                    if ui.checkbox(&mut formula, tr("формула")).changed() {
                        rule.when = if formula {
                            Some(format!(
                                "{field_name} {} {}",
                                if rule.condition == Condition::Above {
                                    ">"
                                } else {
                                    "<"
                                },
                                rule.value
                            ))
                        } else {
                            None
                        };
                        row_changed = true;
                    }
                    if let Some(source) = &mut rule.when {
                        let response =
                            ui.add(egui::TextEdit::singleline(source).desired_width(260.0));
                        if response.changed() {
                            row_changed = true;
                        }
                        response.on_hover_text(tr(CONDITION_HELP));
                        if let Err(error) = Expression::parse(source) {
                            ui.colored_label(RED, "!").on_hover_text(error.to_string());
                        }
                    } else {
                        egui::ComboBox::from_id_salt(("rule-condition", rule_index))
                            .selected_text(match rule.condition {
                                Condition::Above => tr("выше"),
                                Condition::Below => tr("ниже"),
                            })
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut rule.condition,
                                        Condition::Above,
                                        tr("выше"),
                                    )
                                    .clicked()
                                {
                                    row_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut rule.condition,
                                        Condition::Below,
                                        tr("ниже"),
                                    )
                                    .clicked()
                                {
                                    row_changed = true;
                                }
                            });
                        row_changed |= ui
                            .add(
                                egui::DragValue::new(&mut rule.value)
                                    .speed(0.1)
                                    .prefix(tr("значение ")),
                            )
                            .changed();
                    }
                    let mut rgb = parse_color(&rule.color).unwrap_or([255, 85, 85]);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        rule.color = format_color(rgb);
                        row_changed = true;
                    }
                    if ui.small_button("×").clicked() {
                        remove_rule = Some(rule_index);
                    }
                });
                if row_changed {
                    changed = true;
                }
            }
            if let Some(rule_index) = remove_rule {
                indicator.rules.remove(rule_index);
                changed = true;
            }
            if ui.button(tr("Добавить порог")).clicked() {
                indicator.rules.push(Rule::new(
                    Condition::Above,
                    indicator.field.sample(),
                    "#ff5555",
                ));
                changed = true;
            }

            ui.add_space(6.0);
            let mut conditional =
                indicator.show_if.is_some() || indicator.show_if_condition.is_some();
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut conditional, tr("Показывать по условию"))
                    .changed()
                {
                    if conditional {
                        if indicator.show_if.is_none() && indicator.show_if_condition.is_none() {
                            indicator.show_if_condition = Some(Condition::Above);
                            indicator.show_if_value = sample_value(indicator).unwrap_or(0.0);
                        }
                    } else {
                        indicator.show_if = None;
                        indicator.show_if_condition = None;
                    }
                    changed = true;
                }
                if ui.button("?").on_hover_text(tr(CONDITION_HELP)).clicked() {
                    self.show_condition_help = !self.show_condition_help;
                }
            });
            if self.show_condition_help {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(tr(CONDITION_HELP)).size(11.0)).wrap(),
                    );
                });
            }
            if conditional {
                let mut formula = indicator.show_if.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut formula, tr("формула")).changed() {
                        if formula {
                            let source = indicator_source(indicator);
                            let condition = indicator.show_if_condition.unwrap_or_default();
                            let operator = if condition == Condition::Above {
                                ">"
                            } else {
                                "<"
                            };
                            let value = indicator.show_if_value;
                            indicator.show_if = Some(format!("{source} {operator} {value}"));
                            indicator.show_if_condition = None;
                        } else {
                            indicator.show_if = None;
                            if indicator.show_if_condition.is_none() {
                                indicator.show_if_condition = Some(Condition::Above);
                                indicator.show_if_value = sample_value(indicator).unwrap_or(0.0);
                            }
                        }
                        changed = true;
                    }
                });
                if let Some(source) = &mut indicator.show_if {
                    if ui
                        .add(egui::TextEdit::singleline(source).desired_width(320.0))
                        .changed()
                    {
                        changed = true;
                    }
                    match Expression::parse(source) {
                        Ok(expression) => {
                            if let Some(false) =
                                expression.eval_condition(&|name| Field::sample_by_name(name))
                            {
                                ui.label(
                                    egui::RichText::new(
                                        tr("На тестовых значениях условие ложно — индикатор будет скрыт"),
                                    )
                                    .color(GREY),
                                );
                            }
                        }
                        Err(error) => {
                            ui.colored_label(RED, format!("{}: {error}", tr("Ошибка условия")));
                        }
                    }
                } else {
                    let mut condition = indicator.show_if_condition.unwrap_or(Condition::Above);
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(("show-if-condition", index))
                            .selected_text(match condition {
                                Condition::Above => tr("выше"),
                                Condition::Below => tr("ниже"),
                            })
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(&mut condition, Condition::Above, tr("выше"))
                                    .clicked()
                                {
                                    changed = true;
                                }
                                if ui
                                    .selectable_value(&mut condition, Condition::Below, tr("ниже"))
                                    .clicked()
                                {
                                    changed = true;
                                }
                            });
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut indicator.show_if_value)
                                    .speed(0.1)
                                    .prefix(tr("значение ")),
                            )
                            .changed();
                        let unit = indicator.unit().to_string();
                        if !unit.is_empty() {
                            ui.label(egui::RichText::new(unit).color(GREY));
                        }
                    });
                    indicator.show_if_condition = Some(condition);
                }
            }
        }

        if ui
            .button(tr("Сбросить подпись, единицу и точность"))
            .clicked()
        {
            if let Some(indicator) = self.profile.indicators.get_mut(index) {
                indicator.label = None;
                indicator.unit = None;
                indicator.decimals = None;
            }
            changed = true;
        }

        if changed {
            self.profile.sanitise();
            self.mark_dirty();
        }
    }

    fn multi_indicator_editor(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "{}: {}",
                tr("Выбрано индикаторов"),
                self.selected.len()
            ))
            .strong(),
        );
        ui.label(
            egui::RichText::new(
                tr("Общие настройки применяются ко всем выбранным. Позиции удобнее двигать на холсте или стрелками оверлея."),
            )
            .color(GREY),
        );

        let first = self.selected[0];
        let mut size = self.profile.indicators[first].size;
        let mut width = self.profile.indicators[first].width;
        let mut decimals = self.profile.indicators[first].decimals();
        let mut smoothing = self.profile.indicators[first].smoothing_ms.unwrap_or(0);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui
                .add(
                    egui::DragValue::new(&mut size)
                        .range(8.0..=96.0)
                        .speed(0.5)
                        .prefix(tr("шрифт ")),
                )
                .changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut width)
                        .range(20.0..=1000.0)
                        .prefix(tr("ширина ")),
                )
                .changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut decimals)
                        .range(0..=4)
                        .prefix(tr("знаков ")),
                )
                .changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut smoothing)
                        .range(0..=5000)
                        .speed(10.0)
                        .suffix(tr(" мс")),
                )
                .on_hover_text(tr("сглаживание"))
                .changed();
        });

        if changed {
            for index in self.selected.clone() {
                if let Some(indicator) = self.profile.indicators.get_mut(index) {
                    indicator.size = size;
                    indicator.width = width;
                    indicator.decimals = Some(decimals);
                    indicator.smoothing_ms = if smoothing == 0 {
                        None
                    } else {
                        Some(smoothing)
                    };
                }
            }
            self.profile.sanitise();
            self.mark_dirty();
        }
    }

    fn alerts_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr("Звуковые предупреждения"));
        ui.label(
            egui::RichText::new(tr(
                "Условие — формула или порог по индикатору с холста. Звук — встроенный \
                 тон или WAV/OGG из папки config/sounds. Громкость \
                 40–50 % — комфортный уровень, выше — запас для тихих систем.",
            ))
            .color(GREY),
        );
        if self.sound.available() {
            ui.colored_label(GREEN, tr("аудиовыход доступен"));
        } else {
            ui.colored_label(
                GREY,
                tr("аудиовыход недоступен (нужна Windows и звуковое устройство)"),
            );
        }
        ui.add_space(6.0);

        // The alert borrows the profile's alert list mutably, so the indicator
        // list is snapshotted first: label, formula source, sample and unit.
        let choices: Vec<(usize, String, String, f64, String)> = self
            .profile
            .indicators
            .iter()
            .enumerate()
            .map(|(index, indicator)| {
                let source = indicator_source(indicator);
                let number = (index + 1).to_string();
                let label_text = display_label(indicator);
                let label = if indicator.expression.is_some() && indicator.label.is_none() {
                    let short: String = source.chars().take(24).collect();
                    tf_pos("№{} формула: {}", &[number.as_str(), short.as_str()])
                } else {
                    tf_pos("№{} {}", &[number.as_str(), label_text.as_str()])
                };
                (
                    index,
                    label,
                    source,
                    sample_value(indicator).unwrap_or(0.0),
                    indicator.unit().to_string(),
                )
            })
            .collect();

        let mut remove = None;
        let mut test = None;
        let mut changed = false;

        for (index, alert) in self.profile.alerts.iter_mut().enumerate() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut alert.enabled, tr("включено")).changed();
                    if ui.button(tr("Проверить")).clicked() {
                        test = Some((
                            alert.file.clone(),
                            alert.tone_hz,
                            alert.duration_ms,
                            alert.volume,
                        ));
                    }
                    if ui.small_button("×").clicked() {
                        remove = Some(index);
                    }
                    ui.label(
                        egui::RichText::new(tf_pos("№{}", &[&(index + 1).to_string()]))
                            .color(GREY),
                    );
                });

                let mut formula = !alert.when.trim().is_empty();
                ui.horizontal(|ui| {
                    ui.label(tr("Условие"));
                    if ui.checkbox(&mut formula, tr("формула")).changed() {
                        if formula {
                            let source = alert
                                .indicator
                                .and_then(|selected| {
                                    choices.iter().find(|choice| choice.0 == selected)
                                })
                                .map(|choice| choice.2.clone());
                            let operator = if alert.condition == Condition::Above {
                                ">"
                            } else {
                                "<"
                            };
                            alert.when = source.map_or_else(
                                || "load_factor > 8".to_string(),
                                |source| format!("{source} {operator} {}", alert.value),
                            );
                            alert.indicator = None;
                        } else {
                            alert.when.clear();
                            if alert.indicator.is_none() {
                                if let Some((first, _, _, sample, _)) = choices.first() {
                                    alert.indicator = Some(*first);
                                    if alert.value == 0.0 {
                                        alert.value = *sample;
                                    }
                                }
                            }
                        }
                        changed = true;
                    }
                    if !alert.when.trim().is_empty() {
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut alert.when)
                                .desired_width(360.0)
                                .hint_text("load_factor > 8"),
                        );
                        if response.changed() {
                            changed = true;
                        }
                        if let Err(error) = Expression::parse(&alert.when) {
                            ui.colored_label(RED, "!").on_hover_text(error.to_string());
                        }
                    }
                });

                if alert.when.trim().is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(tr("Индикатор"));
                        let selected = alert
                            .indicator
                            .and_then(|selected| choices.iter().find(|choice| choice.0 == selected))
                            .map(|choice| choice.1.clone())
                            .unwrap_or_else(|| tr("выбери индикатор").to_string());
                        egui::ComboBox::from_id_salt(("alert-indicator", index))
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for (choice_index, label, source, sample, _) in &choices {
                                    if ui
                                        .selectable_label(
                                            alert.indicator == Some(*choice_index),
                                            label,
                                        )
                                        .on_hover_text(source)
                                        .clicked()
                                    {
                                        alert.indicator = Some(*choice_index);
                                        // Units differ between indicators; start
                                        // from this one's sample value.
                                        alert.value = *sample;
                                        changed = true;
                                    }
                                }
                            });

                        egui::ComboBox::from_id_salt(("alert-condition", index))
                            .selected_text(match alert.condition {
                                Condition::Above => tr("выше"),
                                Condition::Below => tr("ниже"),
                            })
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut alert.condition,
                                        Condition::Above,
                                        tr("выше"),
                                    )
                                    .clicked()
                                {
                                    changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut alert.condition,
                                        Condition::Below,
                                        tr("ниже"),
                                    )
                                    .clicked()
                                {
                                    changed = true;
                                }
                            });

                        let unit = alert
                            .indicator
                            .and_then(|selected| choices.iter().find(|choice| choice.0 == selected))
                            .map(|choice| choice.4.clone())
                            .unwrap_or_default();
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut alert.value)
                                    .speed(0.1)
                                    .prefix(tr("значение ")),
                            )
                            .changed();
                        if !unit.is_empty() {
                            ui.label(egui::RichText::new(unit).color(GREY));
                        }
                    });
                    if choices.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                tr("На холсте нет индикаторов: добавь индикатор или включи формулу."),
                            )
                            .color(GREY),
                        );
                    }
                }

                ui.horizontal(|ui| {
                    let mut use_file = alert.file.is_some();
                    if ui.checkbox(&mut use_file, tr("файл")).changed() {
                        alert.file = if use_file {
                            Some("sounds/warning.wav".to_string())
                        } else {
                            None
                        };
                        changed = true;
                    }
                    if let Some(file) = &mut alert.file {
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(file)
                                    .desired_width(300.0)
                                    .hint_text("sounds/warning.wav"),
                            )
                            .changed();
                        if !sound_path(file).is_file() {
                            ui.colored_label(RED, tr("файл не найден"));
                        }
                    } else {
                        ui.label(egui::RichText::new(tr("встроенный тон")).color(GREY));
                    }
                });

                ui.horizontal(|ui| {
                    if alert.file.is_none() {
                        ui.label(tr("частота"));
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut alert.tone_hz)
                                    .range(80.0..=4000.0)
                                    .speed(10.0)
                                    .suffix(tr(" Гц")),
                            )
                            .changed();
                        ui.add_enabled_ui(!alert.looped, |ui| {
                            ui.label(tr("длительность"));
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut alert.duration_ms)
                                        .range(20..=2000)
                                        .speed(10.0)
                                        .suffix(tr(" мс")),
                                )
                                .on_hover_text(
                                    tr("при зацикливании тон звучит непрерывно, длительность не используется"),
                                )
                                .changed();
                        });
                    }
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut alert.volume, 0.0..=1.0)
                                .text(tr("громкость"))
                                .custom_formatter(|value, _| {
                                    format!("{:.0} %", value * 100.0)
                                }),
                        )
                        .changed();
                });

                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut alert.looped, tr("зациклить")).changed();
                    ui.add_enabled_ui(!alert.looped, |ui| {
                        ui.label(tr("Частота повтора"));
                        let mut repeat = alert.repeat_ms.unwrap_or(0);
                        if ui
                            .add(
                                egui::DragValue::new(&mut repeat)
                                    .range(0..=60_000)
                                    .speed(100.0)
                                    .suffix(tr(" мс")),
                            )
                            .changed()
                        {
                            alert.repeat_ms = if repeat == 0 { None } else { Some(repeat) };
                            changed = true;
                        }
                        ui.label(
                            egui::RichText::new(if alert.looped {
                                tr("не используется при зацикливании")
                            } else {
                                tr("0 — только в момент срабатывания")
                            })
                            .color(GREY),
                        );
                    });
                });
            });
            ui.add_space(4.0);
        }

        if let Some(index) = remove {
            if index < self.profile.alerts.len() {
                self.profile.alerts.remove(index);
                changed = true;
            }
        }
        if ui.button(tr("Добавить предупреждение")).clicked() {
            if let Some((first, _, _, sample, _)) = choices.first() {
                self.profile.alerts.push(Alert::threshold(*first, *sample));
            } else {
                self.profile.alerts.push(Alert::new("load_factor > 8"));
            }
            changed = true;
        }

        if changed {
            self.profile.sanitise();
            self.mark_dirty();
        }
        if let Some((file, hz, ms, volume)) = test {
            match file {
                Some(file) => self.sound.play_file(&sound_path(&file), volume),
                None => self.sound.play_tone(hz, ms, volume),
            }
        }
    }

    fn add_indicator(&mut self) {
        let y = self
            .profile
            .indicators
            .iter()
            .map(|indicator| indicator.y + indicator.block_height())
            .fold(16.0_f32, f32::max)
            .min((self.profile.canvas.height - 24.0).max(0.0));
        self.profile
            .indicators
            .push(Indicator::new(Field::IasKmh, 16.0, y));
        self.selected = vec![self.profile.indicators.len() - 1];
        self.save_selection();
        self.mark_dirty();
    }

    fn fit_canvas_to_monitor(&mut self) {
        let target = Canvas::primary_monitor();
        // Scale the layout with the new canvas so 1080p → 2K/4K keeps the same
        // relative positions and text sizes instead of bunching at the corner.
        self.profile.rescale_canvas(target);
        // A monitor-sized canvas only lines up with the screen if the window
        // starts at the primary monitor's origin.
        let state = WindowState {
            position: Some([0.0, 0.0]),
        };
        let _ = state.save(&window_state_path());
        self.mark_dirty();
    }
}

impl eframe::App for Settings {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.15);
        self.poll_child();
        self.poll_test();
        self.poll_text_test();
        self.flush_save();
        if self.last_check.elapsed() >= Duration::from_millis(500) {
            self.last_check = Instant::now();
            self.reload_if_changed(ctx);
        }

        self.ui(ctx);
        // Input events repaint immediately; background checks can be slow while
        // the window is idle, and faster only while something is in progress.
        let busy = self.overlay.is_some()
            || self.test_rx.is_some()
            || self.text_test_rx.is_some()
            || self.dirty_at.is_some();
        ctx.request_repaint_after(Duration::from_millis(if busy { 500 } else { 1500 }));
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        // Stop the overlay first: its own profile flush must not race with the
        // final save from this window.
        if let Some(mut child) = self.overlay.take() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&self.heartbeat_path);
        }
        if self.dirty_at.is_some() {
            self.save_now();
        }
    }
}

fn wtaid_tools_path() -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) {
        "wtaid-tools.exe"
    } else {
        "wtaid-tools"
    };
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|directory| directory.join(name))
        .filter(|path| path.is_file())
}

fn field_variable(field: Field, engine: u8) -> String {
    if field.is_engine() && engine > 1 {
        format!("{}_{}", field.name(), engine)
    } else {
        field.name().to_string()
    }
}

fn indicator_source(indicator: &Indicator) -> String {
    indicator
        .expression
        .clone()
        .unwrap_or_else(|| field_variable(indicator.field, indicator.engine))
}

fn sample_value(indicator: &Indicator) -> Option<f64> {
    match &indicator.expression {
        Some(source) => Expression::parse(source)
            .ok()?
            .eval(&|name| Field::sample_by_name(name)),
        None => Some(indicator.field.sample()),
    }
}

fn sample_condition(source: &str) -> Option<bool> {
    Expression::parse(source)
        .ok()?
        .eval_condition(&|name| Field::sample_by_name(name))
}

fn preview_color(indicator: &Indicator, value: Option<f64>) -> egui::Color32 {
    indicator
        .value_color_with(value, sample_condition)
        .and_then(parse_color)
        .map(|[red, green, blue]| egui::Color32::from_rgb(red, green, blue))
        .unwrap_or(egui::Color32::from_gray(245))
}

fn display_label(indicator: &Indicator) -> String {
    let label = indicator.label();
    if !label.is_empty() {
        label.to_string()
    } else if indicator.expression.is_some() {
        tr("формула").to_string()
    } else {
        indicator.field.label().to_string()
    }
}

fn field_choice(field: Field) -> String {
    let unit = field.unit();
    if unit.is_empty() {
        field.label().to_string()
    } else {
        format!("{} ({unit})", field.label())
    }
}

fn overlay_executable() -> Option<PathBuf> {
    let directory = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let name = if cfg!(windows) {
        "wtaid-overlay.exe"
    } else {
        "wtaid-overlay"
    };
    let path = directory.join(name);
    path.is_file().then_some(path)
}
