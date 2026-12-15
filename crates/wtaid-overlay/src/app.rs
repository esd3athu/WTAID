//! The wtaid overlay: a small always-on-top HUD driven by `config.json`.
//!
//! The settings window is a separate process. Everything the overlay shows or
//! does comes from the config file, which it watches: visibility, scale, the
//! optional backdrop, click-through and the hotkey chord can all be changed
//! while it runs. The window position lives in `window.json`, owned by the
//! overlay so the GUI cannot overwrite it while the user is moving the window.
//!
//! Telemetry is polled on its own thread by [`Poller`]; the render loop only
//! drains the channel, so a slow or stopped game never blocks a frame.

use std::fs;
use std::path::PathBuf;
use std::process;
use std::time::{Duration, Instant, SystemTime};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use wtaid_audio::{AlertEngine, LoopAction, SoundPlayer};
use wtaid_config::{
    Config, HEARTBEAT_INTERVAL, HotkeyConfig, HotkeyModifiers, UiState, WindowState,
    heartbeat_path, modified, profile_path, sound_path, ui_state_path, window_state_path,
    write_heartbeat,
};
use wtaid_expr::Expression;
use wtaid_hud::{Canvas, Field, Indicator, Profile, parse_color};
use wtaid_telemetry::{
    Dynamics, DynamicsMonitor, Event, FuelMonitor, FuelStatus, Poller, Readout, TimeEma,
};

use crate::host::FrameRequest;
use crate::ui::{Align, Color, Font, Pos2, Stroke, Ui, Vec2, pos2, vec2};

const BORDER: Color = Color::rgba(255, 255, 255, 35);
const SHADOW: Color = Color::rgba(0, 0, 0, 210);
const LABEL: Color = Color::rgb(205, 205, 205);
const VALUE: Color = Color::rgb(245, 245, 245);
const MISSING: Color = Color::rgb(150, 150, 150);
const WARNING: Color = Color::rgb(235, 185, 95);

/// How often to re-read the monitor layout (hotplug, resolution change).
const MONITOR_REFRESH: Duration = Duration::from_secs(3);

/// One monitor's bounds in physical pixels, as `display-info` reports them.
#[derive(Debug, Clone, Copy)]
struct MonitorRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl MonitorRect {
    fn right(self) -> f32 {
        self.x + self.width
    }

    fn bottom(self) -> f32 {
        self.y + self.height
    }

    fn overlap(self, x: f32, y: f32, width: f32, height: f32) -> f32 {
        let dx = (x + width).min(self.right()) - x.max(self.x);
        let dy = (y + height).min(self.bottom()) - y.max(self.y);
        dx.max(0.0) * dy.max(0.0)
    }

    fn centre_distance_sq(self, cx: f32, cy: f32) -> f32 {
        let dx = cx - (self.x + self.width / 2.0);
        let dy = cy - (self.y + self.height / 2.0);
        dx * dx + dy * dy
    }

    fn clamp(self, x: f32, y: f32, width: f32, height: f32) -> (f32, f32) {
        let max_x = (self.right() - width).max(self.x);
        let max_y = (self.bottom() - height).max(self.y);
        (x.clamp(self.x, max_x), y.clamp(self.y, max_y))
    }
}

/// The monitor layout, refreshed occasionally because it can change.
#[derive(Debug)]
struct Monitors {
    rects: Vec<MonitorRect>,
    /// Primary monitor logical size in points, for resolution/DPI adaptation.
    primary: Option<Vec2>,
    refreshed: Instant,
}

impl Monitors {
    fn new() -> Self {
        let mut monitors = Self {
            rects: Vec::new(),
            primary: None,
            refreshed: Instant::now(),
        };
        monitors.refresh_now();
        monitors
    }

    /// Refresh when the period elapsed; returns whether it refreshed.
    fn refresh(&mut self) -> bool {
        if self.refreshed.elapsed() >= MONITOR_REFRESH {
            self.refresh_now();
            true
        } else {
            false
        }
    }

    #[cfg(windows)]
    fn refresh_now(&mut self) {
        self.refreshed = Instant::now();
        if let Ok(displays) = display_info::DisplayInfo::all() {
            let rects: Vec<MonitorRect> = displays
                .iter()
                .map(|display| MonitorRect {
                    x: display.x as f32,
                    y: display.y as f32,
                    width: display.width as f32,
                    height: display.height as f32,
                })
                .collect();
            if !rects.is_empty() {
                self.rects = rects;
            }
            if let Some(display) = displays
                .iter()
                .find(|display| display.is_primary)
                .or_else(|| displays.first())
            {
                let scale = display.scale_factor.max(0.1);
                self.primary = Some(vec2(
                    display.width as f32 / scale,
                    display.height as f32 / scale,
                ));
            }
        }
    }

    /// Monitor enumeration is Windows-only for now; on other platforms the
    /// empty list makes [`Monitors::clamp`] a no-op.
    #[cfg(not(windows))]
    fn refresh_now(&mut self) {
        self.refreshed = Instant::now();
    }

    /// How much a profile canvas should scale to match the primary monitor.
    fn fit_for(&self, canvas: Canvas) -> f32 {
        self.primary
            .map(|primary| {
                canvas.fit_factor(Canvas {
                    width: primary.x,
                    height: primary.y,
                })
            })
            .unwrap_or(1.0)
    }

    /// Keep a window of `size` (points) inside a monitor. `ppp` converts
    /// points to the physical pixels `display-info` reports.
    fn clamp(&self, position: Pos2, size: Vec2, ppp: f32) -> Pos2 {
        if self.rects.is_empty() {
            return position;
        }
        let ppp = if ppp.is_finite() && ppp > 0.0 {
            ppp
        } else {
            1.0
        };
        let x = position.x * ppp;
        let y = position.y * ppp;
        let width = size.x * ppp;
        let height = size.y * ppp;

        let best = self
            .rects
            .iter()
            .copied()
            .map(|monitor| (monitor, monitor.overlap(x, y, width, height)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, overlap)| *overlap > 0.0)
            .map(|(monitor, _)| monitor)
            .or_else(|| {
                self.rects.iter().copied().min_by(|a, b| {
                    a.centre_distance_sq(x + width / 2.0, y + height / 2.0)
                        .total_cmp(&b.centre_distance_sq(x + width / 2.0, y + height / 2.0))
                })
            })
            .expect("checked non-empty");

        let (x, y) = best.clamp(x, y, width, height);
        pos2(x / ppp, y / ppp)
    }
}

/// How the overlay was started.
#[derive(Debug, Clone, Copy)]
pub struct Launch {
    /// `--interactive`, which forces click-through off for setup.
    pub interactive: bool,
    /// Hide while the game is minimized; live telemetry only.
    pub watch_game: bool,
}

/// Start the overlay. Returns when the window closes.
///
/// # Errors
///
/// Propagates window creation errors.
pub fn run(
    config: Config,
    config_path: PathBuf,
    profile: Profile,
    profile_path: PathBuf,
    launch: Launch,
    poller: Poller,
) -> anyhow::Result<()> {
    let stored = WindowState::load(&window_state_path());
    let position = stored
        .position
        .map(|[x, y]| pos2(x, y))
        .unwrap_or_else(|| pos2(24.0, 24.0));
    let fit = profile.canvas.fit_factor(Canvas::primary_monitor());
    let size = window_size(&profile, config.overlay.scale * fit);
    let options = crate::host::Options {
        title: "WTAID".to_string(),
        position,
        size,
        // Opening a window that takes focus pauses War Thunder, which pauses
        // the telemetry. Start in the background, click-through when asked.
        click_through: !launch.interactive && config.overlay.click_through,
    };

    let mut overlay = Overlay::new(
        config,
        config_path,
        profile,
        profile_path,
        launch,
        poller,
        position,
    );
    crate::host::run(options, |ui| overlay.frame(ui))
}

fn window_size(profile: &Profile, scale: f32) -> Vec2 {
    vec2(profile.canvas.width, profile.canvas.height) * scale
}

/// One displayed frame: the HUD model plus the stateful fuel estimate.
struct HudFrame {
    readout: Readout,
    fuel: FuelStatus,
    dynamics: Dynamics,
    t_ms: u64,
    /// Source sequence number; lets per-frame work run once per telemetry
    /// frame instead of once per repaint.
    seq: u64,
}

struct Smoother {
    field: Field,
    engine: u8,
    filter: TimeEma,
}

struct CompiledIndicator {
    value: Option<Result<Expression, String>>,
    show_if: Option<Result<Expression, String>>,
    rules: Vec<Option<Result<Expression, String>>>,
    /// Precomputed label and colours: the profile changes far less often than
    /// the HUD repaints.
    label: String,
    base_color: Color,
    rule_colors: Vec<Color>,
}

impl CompiledIndicator {
    fn new(indicator: &Indicator) -> Self {
        Self {
            value: indicator.expression.as_deref().map(compile_source),
            show_if: indicator.show_if.as_deref().map(compile_source),
            rules: indicator
                .rules
                .iter()
                .map(|rule| rule.when.as_deref().map(compile_source))
                .collect(),
            label: indicator.label(),
            base_color: parsed_color(indicator.color.as_deref()),
            rule_colors: indicator
                .rules
                .iter()
                .map(|rule| parsed_color(Some(&rule.color)))
                .collect(),
        }
    }
}

fn parsed_color(text: Option<&str>) -> Color {
    text.and_then(parse_color)
        .map(|[red, green, blue]| Color::rgb(red, green, blue))
        .unwrap_or(VALUE)
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Left,
    Right,
    Up,
    Down,
    ToggleVisible,
    ResetPosition,
    Quit,
    /// Cancel the in-game text-region picker.
    #[cfg(feature = "text")]
    CancelPick,
}

#[derive(Debug, Default)]
struct Held {
    left: bool,
    right: bool,
    up: bool,
    down: bool,
}

/// Global hotkeys, registered system-wide so indicators can be moved and the
/// overlay hidden while the game has focus.
struct Hotkeys {
    manager: GlobalHotKeyManager,
    keys: Vec<HotKey>,
    bindings: Vec<(u32, Action)>,
}

#[cfg(feature = "text")]
impl Hotkeys {
    /// Register one extra key at runtime, for example Escape while the picker
    /// is open. Returns whether the system accepted it.
    fn add(&mut self, key: HotKey, action: Action) -> bool {
        if self.manager.register(key).is_err() {
            return false;
        }
        self.keys.push(key);
        self.bindings.push((key.id(), action));
        true
    }

    /// Release a key registered with [`Hotkeys::add`].
    fn remove(&mut self, key: HotKey) {
        let _ = self.manager.unregister(key);
        self.keys.retain(|registered| registered.id() != key.id());
        self.bindings.retain(|(id, _)| *id != key.id());
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        // Re-registering the same chord after a settings change must not fail
        // with "already registered" in the same process, so release them first.
        for key in &self.keys {
            let _ = self.manager.unregister(*key);
        }
    }
}

impl Hotkeys {
    fn new(config: &HotkeyConfig) -> Result<Self, global_hotkey::Error> {
        let manager = GlobalHotKeyManager::new()?;
        let mods = Some(match config.modifiers {
            HotkeyModifiers::AltShift => Modifiers::ALT | Modifiers::SHIFT,
            HotkeyModifiers::CtrlAlt => Modifiers::CONTROL | Modifiers::ALT,
        });
        let keys = [
            (HotKey::new(mods, Code::ArrowLeft), Action::Left),
            (HotKey::new(mods, Code::ArrowRight), Action::Right),
            (HotKey::new(mods, Code::ArrowUp), Action::Up),
            (HotKey::new(mods, Code::ArrowDown), Action::Down),
            (HotKey::new(mods, Code::KeyH), Action::ToggleVisible),
            (HotKey::new(mods, Code::KeyR), Action::ResetPosition),
            (HotKey::new(mods, Code::KeyQ), Action::Quit),
        ];
        // Register one by one: a single unavailable key (a broken X keymap, an
        // application that already owns a chord) must not disable the rest.
        let mut bindings = Vec::new();
        let mut registered = Vec::new();
        for (key, action) in keys {
            match manager.register(key) {
                Ok(()) => {
                    bindings.push((key.id(), action));
                    registered.push(key);
                }
                Err(error) => eprintln!("wtaid: hotkey {:?} unavailable: {error}", key.key),
            }
        }
        Ok(Self {
            manager,
            keys: registered,
            bindings,
        })
    }

    fn action(&self, id: u32) -> Option<Action> {
        self.bindings
            .iter()
            .find_map(|(binding, action)| (*binding == id).then_some(*action))
    }
}

fn new_hotkeys(config: &HotkeyConfig) -> Option<Hotkeys> {
    if !config.enabled {
        return None;
    }
    if !hotkeys_available() {
        eprintln!("wtaid: no X11 display, global hotkeys disabled");
        return None;
    }
    match Hotkeys::new(config) {
        Ok(hotkeys) => Some(hotkeys),
        Err(error) => {
            eprintln!("wtaid: cannot register the global hotkeys: {error}");
            None
        }
    }
}

/// The X11 backend of `global-hotkey` blocks when there is no display, so only
/// try when one exists. Windows and macOS always have one.
#[cfg(all(unix, not(target_os = "macos")))]
fn hotkeys_available() -> bool {
    std::env::var_os("DISPLAY").is_some()
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn hotkeys_available() -> bool {
    true
}

struct Overlay {
    poller: Poller,
    monitor: FuelMonitor,
    dynamics: DynamicsMonitor,
    latest: Option<HudFrame>,
    /// Last connection problem, shown instead of pretending the HUD is live.
    status: Option<String>,
    /// `--interactive`, which forces click-through off for setup.
    interactive: bool,
    config: Config,
    config_path: PathBuf,
    config_mtime: Option<SystemTime>,
    profile: Profile,
    profile_path: PathBuf,
    profile_mtime: Option<SystemTime>,
    profile_dirty: bool,
    profile_changed_at: Instant,
    selection: Vec<usize>,
    selection_path: PathBuf,
    selection_mtime: Option<SystemTime>,
    window_path: PathBuf,
    window_mtime: Option<SystemTime>,
    heartbeat: PathBuf,
    last_heartbeat: Instant,
    last_check: Instant,
    position: Option<Pos2>,
    position_dirty: bool,
    position_changed_at: Instant,
    dragging: bool,
    held: Held,
    hotkeys: Option<Hotkeys>,
    monitors: Monitors,
    /// Resolution/DPI adaptation factor from the profile canvas to the monitor.
    monitor_fit: f32,
    active_aircraft: Option<String>,
    smoothed: Vec<Option<f64>>,
    smoothers: Vec<Smoother>,
    /// Reused per frame: smoothing reads the indicators through it.
    raw_values: Vec<Option<f64>>,
    /// Smoothing settings, rebuilt only when the profile changes.
    smoother_specs: Vec<(Field, u8, Option<f64>)>,
    /// Per-indicator draw state, recomputed only on a new telemetry frame.
    visible_flags: Vec<bool>,
    display_colours: Vec<Color>,
    formatted_values: Vec<String>,
    /// Last telemetry frame processed by smoothing and alerts.
    smoothed_seq: Option<u64>,
    alerts_seq: Option<u64>,
    /// Whether the next frame has visible changes to draw.
    redraw: bool,
    /// When the last frame with valid telemetry arrived.
    last_valid_frame: Option<Instant>,
    compiled: Vec<CompiledIndicator>,
    alert_conditions: Vec<Result<Expression, String>>,
    alert_engine: AlertEngine,
    sound: SoundPlayer,
    /// Hide while the game is minimized; live telemetry only.
    game_rx: Option<std::sync::mpsc::Receiver<Option<bool>>>,
    game_visible: bool,
    #[cfg(feature = "text")]
    text_items: std::sync::Arc<std::sync::Mutex<Vec<wtaid_hud::TextItem>>>,
    #[cfg(feature = "text")]
    text_values: Vec<String>,
    #[cfg(feature = "text")]
    text_worker: Option<crate::text::Worker>,
    #[cfg(feature = "text")]
    text_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Whether the last frame was an aircraft in play; leaving it resets the
    /// text counters.
    #[cfg(feature = "text")]
    text_flying: bool,
    /// Active in-game region pick, when one was requested by the settings.
    #[cfg(feature = "text")]
    picker: Option<crate::pick::Picker>,
    /// Position to restore when the picker closes.
    #[cfg(feature = "text")]
    picker_position: Option<Pos2>,
    /// Temporary global Escape while the picker is open.
    #[cfg(feature = "text")]
    picker_escape: Option<HotKey>,
}

impl Overlay {
    fn new(
        config: Config,
        config_path: PathBuf,
        profile: Profile,
        profile_path: PathBuf,
        launch: Launch,
        poller: Poller,
        position: Pos2,
    ) -> Self {
        let heartbeat = heartbeat_path();
        let _ = write_heartbeat(&heartbeat, process::id());
        let window_path = window_state_path();
        let selection_path = ui_state_path();
        let mut selection = UiState::load(&selection_path).selected;
        selection.retain(|index| *index < profile.indicators.len());
        let hotkeys = new_hotkeys(&config.hotkeys);
        // Reading the window list is done on its own thread: a blocked window
        // must never stall the HUD.
        let game_rx = if launch.watch_game && !launch.interactive {
            let (sender, receiver) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("wtaid-game-window".to_string())
                .spawn(move || {
                    loop {
                        if sender.send(wtaid_game::is_active()).is_err() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    }
                });
            spawned.ok().map(|_| receiver)
        } else {
            None
        };

        #[cfg(feature = "text")]
        let text_items = std::sync::Arc::new(std::sync::Mutex::new(profile.texts.clone()));
        #[cfg(feature = "text")]
        let text_values = vec![String::new(); profile.texts.len()];
        #[cfg(feature = "text")]
        let text_active = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(feature = "text")]
        let text_worker = if profile.texts.iter().any(|text| text.visible) {
            crate::text::Worker::spawn(text_items.clone(), text_active.clone())
        } else {
            None
        };

        let monitors = Monitors::new();
        let monitor_fit = monitors.fit_for(profile.canvas);

        let mut overlay = Self {
            poller,
            monitor: FuelMonitor::new(),
            dynamics: DynamicsMonitor::new(),
            latest: None,
            status: None,
            interactive: launch.interactive,
            config,
            config_mtime: modified(&config_path),
            config_path,
            profile,
            profile_mtime: modified(&profile_path),
            profile_path,
            profile_dirty: false,
            profile_changed_at: Instant::now(),
            selection,
            selection_mtime: modified(&selection_path),
            selection_path,
            window_mtime: modified(&window_path),
            window_path,
            heartbeat,
            last_heartbeat: Instant::now(),
            last_check: Instant::now(),
            position: Some(position),
            position_dirty: false,
            position_changed_at: Instant::now(),
            dragging: false,
            held: Held::default(),
            hotkeys,
            monitors,
            monitor_fit,
            active_aircraft: None,
            smoothed: Vec::new(),
            smoothers: Vec::new(),
            raw_values: Vec::new(),
            smoother_specs: Vec::new(),
            visible_flags: Vec::new(),
            display_colours: Vec::new(),
            formatted_values: Vec::new(),
            smoothed_seq: None,
            alerts_seq: None,
            redraw: true,
            last_valid_frame: None,
            compiled: Vec::new(),
            alert_conditions: Vec::new(),
            alert_engine: AlertEngine::new(),
            sound: SoundPlayer::new(),
            game_rx,
            game_visible: true,
            #[cfg(feature = "text")]
            text_items,
            #[cfg(feature = "text")]
            text_values,
            #[cfg(feature = "text")]
            text_worker,
            #[cfg(feature = "text")]
            text_active,
            #[cfg(feature = "text")]
            text_flying: false,
            #[cfg(feature = "text")]
            picker: None,
            #[cfg(feature = "text")]
            picker_position: None,
            #[cfg(feature = "text")]
            picker_escape: None,
        };
        overlay.compile_profile();
        overlay
    }

    fn draggable(&self) -> bool {
        self.interactive || !self.config.overlay.click_through
    }

    /// Effective scale including the monitor-resolution adaptation.
    fn effective_scale(&self) -> f32 {
        self.config.overlay.scale * self.monitor_fit
    }

    fn current_window_size(&self) -> Vec2 {
        window_size(&self.profile, self.effective_scale())
    }

    /// Take everything the poller produced since the last frame. Never blocks.
    fn drain(&mut self) {
        while let Ok(event) = self.poller.events().try_recv() {
            match event {
                Event::Snapshot(snapshot) => {
                    let readout = snapshot.readout();
                    // An invalid frame is not always a departure: the game's
                    // local server stalls for a second or two while loading,
                    // and a respawn goes through a brief `valid: false`. With
                    // `hide_in_hangar` each of those used to blink the HUD.
                    // Keep the last good frame for a few seconds and only
                    // believe a lasting invalid state.
                    if !readout.valid {
                        let recent = self
                            .last_valid_frame
                            .is_some_and(|at| at.elapsed() < Duration::from_secs(5));
                        if recent {
                            continue;
                        }
                    } else {
                        self.last_valid_frame = Some(Instant::now());
                    }
                    let fuel = self.monitor.update(snapshot.fetched_at_ms, &readout);
                    let mut dynamics = self.dynamics.update(snapshot.fetched_at_ms, &readout);
                    let flying = is_flying(&readout);
                    if !flying {
                        self.dynamics.reset();
                        dynamics = Dynamics::default();
                    }
                    #[cfg(feature = "text")]
                    {
                        if flying != self.text_flying {
                            self.text_flying = flying;
                            self.text_active
                                .store(flying, std::sync::atomic::Ordering::Relaxed);
                        }
                        if !flying {
                            // Also drops a value that was captured just before
                            // the transition and arrived after the clear.
                            for value in &mut self.text_values {
                                value.clear();
                            }
                        }
                    }
                    self.latest = Some(HudFrame {
                        readout,
                        fuel,
                        dynamics,
                        t_ms: snapshot.fetched_at_ms,
                        seq: snapshot.seq,
                    });
                    self.status = None;
                    self.redraw = true;
                }
                Event::Error { message, retry_in } => {
                    self.status = Some(format!("{message} (retry {:.0}s)", retry_in.as_secs_f32()));
                    self.redraw = true;
                }
                Event::Exhausted => {
                    self.status = Some("replay finished".to_string());
                    self.redraw = true;
                }
            }
        }
    }

    fn drain_hotkeys(&mut self, ui: &mut Ui<'_>) {
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            let Some(action) = self.hotkeys.as_ref().and_then(|keys| keys.action(event.id)) else {
                continue;
            };
            let down = event.state == HotKeyState::Pressed;
            match action {
                Action::Left => self.held.left = down,
                Action::Right => self.held.right = down,
                Action::Up => self.held.up = down,
                Action::Down => self.held.down = down,
                Action::ToggleVisible if down => self.toggle_visible(),
                Action::ResetPosition if down => self.reset_position(ui),
                Action::Quit if down => ui.close(),
                #[cfg(feature = "text")]
                Action::CancelPick if down && self.picker.is_some() => self.close_picker(ui),
                _ => {}
            }
        }
    }

    fn toggle_visible(&mut self) {
        match Config::update(&self.config_path, |config| {
            config.overlay.visible = !config.overlay.visible;
        }) {
            Ok(config) => {
                self.config = config;
                self.config_mtime = modified(&self.config_path);
            }
            Err(error) => {
                eprintln!("wtaid: cannot save visibility: {error}");
                self.config.overlay.visible = !self.config.overlay.visible;
            }
        }
        self.redraw = true;
    }

    fn reset_position(&mut self, ui: &mut Ui<'_>) {
        let target = pos2(24.0, 24.0);
        ui.set_position(target);
        self.position = Some(target);
        self.save_window_state();
    }

    /// Move the selected indicators, or every indicator when nothing is
    /// selected, while a direction is held. The overlay window itself stays put
    /// so the canvas coordinates keep matching the screen.
    fn move_indicators(&mut self) {
        let mut delta = Vec2::ZERO;
        if self.held.left {
            delta.x -= self.config.hotkeys.move_step;
        }
        if self.held.right {
            delta.x += self.config.hotkeys.move_step;
        }
        if self.held.up {
            delta.y -= self.config.hotkeys.move_step;
        }
        if self.held.down {
            delta.y += self.config.hotkeys.move_step;
        }
        if delta.length_sq() == 0.0 {
            return;
        }

        if self.selection.is_empty() {
            for indicator in &mut self.profile.indicators {
                indicator.x += delta.x;
                indicator.y += delta.y;
            }
        } else {
            for &index in &self.selection {
                if let Some(indicator) = self.profile.indicators.get_mut(index) {
                    indicator.x += delta.x;
                    indicator.y += delta.y;
                }
            }
        }
        self.profile.sanitise();
        self.profile_dirty = true;
        self.profile_changed_at = Instant::now();
        self.redraw = true;
    }

    fn flush_profile(&mut self) {
        if self.profile_dirty && self.profile_changed_at.elapsed() >= Duration::from_millis(400) {
            self.save_profile();
            self.profile_dirty = false;
        }
    }

    /// Save the overlay's indicator positions without clobbering edits the
    /// settings window made in the same file (alerts, fields, text items).
    ///
    /// The overlay only owns `x`/`y`; everything else is re-read from disk. If
    /// the indicator count changed, the position changes are discarded rather
    /// than written over a profile that no longer matches.
    fn save_profile(&mut self) {
        if let Ok(mut disk) = Profile::load(&self.profile_path) {
            merge_positions(&mut disk, &self.profile);
            self.profile = disk;
        }
        self.profile.sanitise();
        match self.profile.save(&self.profile_path) {
            Ok(()) => {
                self.profile_mtime = modified(&self.profile_path);
                #[cfg(feature = "text")]
                self.sync_text_items();
            }
            Err(error) => eprintln!("wtaid: cannot save the profile: {error}"),
        }
    }

    /// Pull the window back if it ended up outside every monitor. Runs every
    /// frame except while the user is dragging, where the OS owns the position.
    fn keep_on_screen(&mut self, ui: &mut Ui<'_>) {
        if self.dragging {
            return;
        }
        #[cfg(feature = "text")]
        if self.picker.is_some() {
            return;
        }
        let Some(current) = ui.outer_position().or(self.position) else {
            return;
        };
        let size = self.current_window_size();
        let target = self.monitors.clamp(current, size, ui.pixels_per_point());
        if (target - current).length() > 0.5 {
            ui.set_position(target);
            self.position = Some(target);
            self.position_dirty = true;
            self.position_changed_at = Instant::now();
        }
    }

    fn handle_drag(&mut self, ui: &mut Ui<'_>) {
        if !self.draggable() {
            self.dragging = false;
            return;
        }
        let input = ui.input();
        let (pressed, down) = (input.primary_pressed, input.primary_down);
        if pressed {
            ui.start_drag();
            self.dragging = true;
        }
        if self.dragging && !down {
            self.dragging = false;
            if let Some(position) = ui.outer_position() {
                let size = self.current_window_size();
                let position = self.monitors.clamp(position, size, ui.pixels_per_point());
                ui.set_position(position);
                self.position = Some(position);
                self.position_dirty = true;
                self.position_changed_at = Instant::now();
            }
        }
    }

    fn check_files(&mut self, ui: &mut Ui<'_>) {
        if self.last_check.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.last_check = Instant::now();

        let config_mtime = modified(&self.config_path);
        if config_mtime != self.config_mtime {
            self.config_mtime = config_mtime;
            if let Ok(fresh) = Config::load(&self.config_path) {
                self.apply_config(fresh, ui);
            }
        }

        if !self.profile_dirty {
            let profile_mtime = modified(&self.profile_path);
            if profile_mtime != self.profile_mtime {
                self.profile_mtime = profile_mtime;
                if let Ok(fresh) = Profile::load(&self.profile_path) {
                    self.apply_profile(fresh, ui);
                }
            }
        }

        let selection_mtime = modified(&self.selection_path);
        if selection_mtime != self.selection_mtime {
            self.selection_mtime = selection_mtime;
            let mut state = UiState::load(&self.selection_path);
            state.sanitise(self.profile.indicators.len());
            self.selection = state.selected;
        }

        #[cfg(feature = "text")]
        self.poll_pick(ui);

        let window_mtime = modified(&self.window_path);
        if window_mtime != self.window_mtime {
            self.window_mtime = window_mtime;
            let state = WindowState::load(&self.window_path);
            if let Some([x, y]) = state.position {
                let size = self.current_window_size();
                let target = self.monitors.clamp(pos2(x, y), size, ui.pixels_per_point());
                if self
                    .position
                    .is_none_or(|current| (current - target).length() > 1.0)
                {
                    ui.set_position(target);
                    self.position = Some(target);
                }
            }
        }
    }

    fn apply_config(&mut self, fresh: Config, ui: &mut Ui<'_>) {
        let scale_changed = (fresh.overlay.scale - self.config.overlay.scale).abs() > f32::EPSILON;
        let click_through_changed =
            fresh.overlay.click_through != self.config.overlay.click_through;
        // Only a chord or the enable switch changes registration; the move
        // step is read every frame and must not cause a re-register.
        let hotkeys_changed = fresh.hotkeys.enabled != self.config.hotkeys.enabled
            || fresh.hotkeys.modifiers != self.config.hotkeys.modifiers;
        let profile_changed = fresh.overlay.profile != self.config.overlay.profile;
        let binding_changed = fresh.aircraft != self.config.aircraft;

        self.config = fresh;
        self.redraw = true;
        if binding_changed {
            // Re-apply the mapping to the aircraft we are already in.
            self.active_aircraft = None;
        }

        if profile_changed {
            let path = profile_path(&self.config.overlay.profile);
            let fresh = Profile::load_or_default(&path);
            self.replace_profile(fresh, path, ui);
        } else if scale_changed {
            self.resize_to_canvas(ui);
        }
        if click_through_changed {
            ui.set_click_through(!self.interactive && self.config.overlay.click_through);
        }
        if hotkeys_changed {
            self.hotkeys = new_hotkeys(&self.config.hotkeys);
            self.held = Held::default();
        }
    }

    /// Switch to the mapped profile when entering an aircraft, if the optional
    /// binding is enabled. A manual profile switch in the same aircraft is not
    /// undone: this only runs when the aircraft type changes.
    fn bind_aircraft(&mut self, ui: &mut Ui<'_>) {
        let (valid, aircraft) = match &self.latest {
            Some(hud) => (hud.readout.valid, hud.readout.aircraft.as_deref()),
            None => {
                self.active_aircraft = None;
                return;
            }
        };
        if !valid {
            self.active_aircraft = None;
            return;
        }
        let Some(aircraft) = aircraft else {
            return;
        };
        if self.active_aircraft.as_deref() == Some(aircraft) {
            return;
        }
        self.active_aircraft = Some(aircraft.to_string());
        self.smoothed.clear();
        self.smoothers.clear();
        if !self.config.aircraft.enabled {
            return;
        }
        let mapped = self
            .config
            .aircraft
            .profile_for(aircraft)
            .map(ToString::to_string);
        let standard = self.config.aircraft.default_profile.trim();
        let Some(target) = mapped.or_else(|| (!standard.is_empty()).then(|| standard.to_string()))
        else {
            return;
        };
        if target == self.config.overlay.profile {
            return;
        }

        let path = profile_path(&target);
        let profile = match Profile::load(&path) {
            Ok(profile) => profile,
            Err(error) => {
                eprintln!("wtaid: aircraft {aircraft}: cannot load profile {target}: {error}");
                return;
            }
        };

        self.replace_profile(profile, path, ui);
        self.config.overlay.profile = target.clone();
        match Config::update(&self.config_path, |config| {
            config.overlay.profile = target.clone();
        }) {
            Ok(config) => {
                self.config = config;
                self.config_mtime = modified(&self.config_path);
            }
            Err(error) => eprintln!("wtaid: cannot persist the aircraft profile: {error}"),
        }
    }

    /// Recompute the displayed values, smoothing the ones that asked for it.
    ///
    /// Runs every frame; the time-based filter ignores a repeated timestamp, so
    /// a value advances once per new telemetry frame, not once per repaint.
    fn update_smoothing(&mut self) {
        let Some(hud) = &self.latest else {
            self.smoothed.clear();
            self.smoothers.clear();
            self.smoothed_seq = None;
            return;
        };
        let count = self.profile.indicators.len();
        if !hud.readout.valid {
            self.smoothed.clear();
            self.smoothed.resize(count, None);
            self.smoothers.clear();
            self.smoothed_seq = None;
            return;
        }
        // The filter is time-based and the values only change with a new
        // telemetry frame; repaints at the HUD rate must not re-evaluate every
        // expression and re-push the same sample.
        if self.smoothed_seq == Some(hud.seq)
            && self.smoothed.len() == count
            && self.smoothers.len() == count
        {
            return;
        }
        self.smoothed_seq = Some(hud.seq);
        self.redraw = true;

        let t_ms = hud.t_ms;
        self.raw_values.clear();
        self.raw_values
            .extend(
                self.profile
                    .indicators
                    .iter()
                    .enumerate()
                    .map(|(index, indicator)| {
                        indicator_raw_value(
                            indicator,
                            self.compiled.get(index),
                            &hud.readout,
                            &hud.fuel,
                            &hud.dynamics,
                        )
                    }),
            );

        self.smoothed.resize(count, None);
        if self.smoothers.len() != count {
            self.smoothers.clear();
            self.smoothers.reserve(count);
            for (field, engine, tau) in &self.smoother_specs {
                self.smoothers.push(Smoother {
                    field: *field,
                    engine: *engine,
                    filter: TimeEma::new(tau.unwrap_or(0.3)),
                });
            }
        }

        for index in 0..count {
            let (field, engine, tau) = self.smoother_specs[index];
            let Some(raw) = self.raw_values[index] else {
                self.smoothed[index] = None;
                if let Some(smoother) = self.smoothers.get_mut(index) {
                    smoother.filter.reset();
                }
                continue;
            };
            let Some(tau) = tau else {
                self.smoothed[index] = Some(raw);
                if let Some(smoother) = self.smoothers.get_mut(index) {
                    smoother.filter.reset();
                }
                continue;
            };
            let smoother = &mut self.smoothers[index];
            if smoother.field != field || smoother.engine != engine {
                smoother.field = field;
                smoother.engine = engine;
                smoother.filter = TimeEma::new(tau);
            } else {
                smoother.filter.set_tau(tau);
            }
            self.smoothed[index] = Some(smoother.filter.push(raw, t_ms));
        }

        // Visibility, colour and display text depend only on this frame and
        // profile, not on how often the HUD repaints.
        let mut visible = std::mem::take(&mut self.visible_flags);
        let mut colours = std::mem::take(&mut self.display_colours);
        let mut formatted = std::mem::take(&mut self.formatted_values);
        visible.clear();
        colours.clear();
        formatted.clear();
        for (index, indicator) in self.profile.indicators.iter().enumerate() {
            let value = self.smoothed.get(index).copied().flatten();
            let compiled = self.compiled.get(index);
            let shown = indicator_visible(
                indicator,
                compiled,
                value,
                &hud.readout,
                &hud.fuel,
                &hud.dynamics,
            );
            visible.push(shown);
            let colour = match value {
                None => MISSING,
                Some(_) if shown => indicator_color_for(
                    indicator,
                    compiled,
                    value,
                    &hud.readout,
                    &hud.fuel,
                    &hud.dynamics,
                ),
                Some(_) => VALUE,
            };
            colours.push(colour);
            formatted.push(match value {
                Some(value) => indicator.format(value),
                None => "—".to_string(),
            });
        }
        self.visible_flags = visible;
        self.display_colours = colours;
        self.formatted_values = formatted;
    }

    fn compile_profile(&mut self) {
        self.compiled = self
            .profile
            .indicators
            .iter()
            .map(CompiledIndicator::new)
            .collect();
        self.smoother_specs = self
            .profile
            .indicators
            .iter()
            .map(|indicator| {
                (
                    indicator.field,
                    indicator.engine,
                    indicator.smoothing_seconds(),
                )
            })
            .collect();
        self.alert_conditions = self
            .profile
            .alerts
            .iter()
            .map(|alert| compile_source(&alert.when))
            .collect();
        self.alert_engine.reset();
        self.sound.stop_all_loops();
        self.smoothed_seq = None;
        self.alerts_seq = None;
    }

    fn update_alerts(&mut self) {
        let Some(hud) = &self.latest else {
            self.alert_engine.reset();
            self.sound.stop_all_loops();
            self.alerts_seq = None;
            return;
        };
        if !is_flying(&hud.readout) {
            self.alert_engine.reset();
            self.sound.stop_all_loops();
            self.alerts_seq = None;
            return;
        }
        if self.alerts_seq == Some(hud.seq) {
            return;
        }
        self.alerts_seq = Some(hud.seq);

        for (index, alert) in self.profile.alerts.iter().enumerate() {
            // Threshold alerts compare the indicator on the canvas with a
            // number; formula alerts use the compiled expression. The raw
            // value is used, not the smoothed display value.
            let condition = if alert.when.trim().is_empty() {
                alert
                    .indicator
                    .and_then(|item| {
                        // Like a colour threshold, compare what the HUD shows:
                        // the smoothed value of that indicator.
                        self.profile.indicators.get(item)?;
                        self.smoothed.get(item).copied().flatten()
                    })
                    .is_some_and(|value| alert.condition.matches(value, alert.value))
            } else {
                self.alert_conditions
                    .get(index)
                    .and_then(|parsed| parsed.as_ref().ok())
                    .and_then(|expression| {
                        expression.eval_condition(&|name| {
                            Field::value_by_name(name, &hud.readout, &hud.fuel, &hud.dynamics)
                        })
                    })
                    .unwrap_or(false)
            };

            if alert.looped {
                match self.alert_engine.loop_action(index, alert, condition) {
                    LoopAction::Start => {
                        if let Some(file) = &alert.file {
                            self.sound
                                .play_file_loop(index, &sound_path(file), alert.volume);
                        } else {
                            self.sound
                                .play_tone_loop(index, alert.tone_hz, alert.volume);
                        }
                    }
                    LoopAction::Stop => self.sound.stop_loop(index),
                    LoopAction::Keep => {}
                }
                continue;
            }

            if !self
                .alert_engine
                .should_play(index, alert, condition, hud.t_ms)
            {
                continue;
            }
            if let Some(file) = &alert.file {
                self.sound.play_file(&sound_path(file), alert.volume);
            } else {
                self.sound
                    .play_tone(alert.tone_hz, alert.duration_ms, alert.volume);
            }
        }
    }

    fn resize_to_canvas(&mut self, ui: &mut Ui<'_>) {
        let size = self.current_window_size();
        ui.set_size(size);
        self.redraw = true;
    }

    /// Install a profile from disk and bring every cached piece of overlay
    /// state in sync with it.
    fn replace_profile(&mut self, fresh: Profile, path: PathBuf, ui: &mut Ui<'_>) {
        let canvas_changed = (fresh.canvas.width - self.profile.canvas.width).abs() > f32::EPSILON
            || (fresh.canvas.height - self.profile.canvas.height).abs() > f32::EPSILON;
        self.profile = fresh;
        let new_fit = self.monitors.fit_for(self.profile.canvas);
        let fit_changed = (new_fit - self.monitor_fit).abs() > 1e-4;
        self.monitor_fit = new_fit;
        self.profile_path = path;
        self.profile_mtime = modified(&self.profile_path);
        self.profile_dirty = false;
        self.redraw = true;
        #[cfg(feature = "text")]
        {
            self.text_values
                .resize(self.profile.texts.len(), String::new());
            if let Ok(mut items) = self.text_items.lock() {
                *items = self.profile.texts.clone();
            }
            self.ensure_text_worker();
        }
        self.compile_profile();
        self.selection
            .retain(|index| *index < self.profile.indicators.len());
        self.smoothed.clear();
        self.smoothers.clear();
        if canvas_changed || fit_changed {
            self.resize_to_canvas(ui);
        }
    }

    fn apply_profile(&mut self, fresh: Profile, ui: &mut Ui<'_>) {
        let path = self.profile_path.clone();
        self.replace_profile(fresh, path, ui);
    }

    fn save_window_state(&mut self) {
        let state = WindowState {
            position: self.position.map(|position| [position.x, position.y]),
        };
        if state.save(&self.window_path).is_ok() {
            self.window_mtime = modified(&self.window_path);
        }
        self.position_dirty = false;
    }

    fn flush_position(&mut self) {
        if self.position_dirty && self.position_changed_at.elapsed() >= Duration::from_millis(400) {
            self.save_window_state();
        }
    }

    fn heartbeat(&mut self) {
        if self.last_heartbeat.elapsed() >= HEARTBEAT_INTERVAL {
            let _ = write_heartbeat(&self.heartbeat, process::id());
            self.last_heartbeat = Instant::now();
        }
    }

    fn draw(&mut self, ui: &mut Ui<'_>) {
        #[cfg(feature = "text")]
        if let Some(picker) = self.picker.as_mut() {
            let outcome = picker.show(ui, ui.screen_rect());
            match outcome {
                crate::pick::Outcome::Continue => {}
                crate::pick::Outcome::Cancel => self.close_picker(ui),
                crate::pick::Outcome::Done {
                    index,
                    search,
                    anchor,
                    window_size,
                } => self.finish_picker(ui, index, search, anchor, window_size),
            }
            return;
        }
        if !self.config.overlay.visible {
            return;
        }
        if self.config.overlay.hide_when_minimized && !self.game_visible {
            return;
        }
        if self.config.overlay.hide_in_hangar
            && self
                .latest
                .as_ref()
                .is_some_and(|hud| !is_flying(&hud.readout))
        {
            return;
        }

        let scale = self.effective_scale();
        let rect = ui.screen_rect();
        let corner = 10.0 * scale;
        if self.config.overlay.backdrop > 0 {
            ui.rect_filled(
                rect,
                corner,
                Color::rgba(0, 0, 0, self.config.overlay.backdrop),
            );
            ui.rect_stroke(rect, corner, Stroke::new(1.0_f32, BORDER));
        }
        let origin = rect.min;

        let Some(hud) = &self.latest else {
            shadowed_text(
                ui,
                origin + vec2(12.0 * scale, 12.0 * scale),
                Align::LEFT_TOP,
                "waiting for telemetry",
                Font::proportional(14.0 * scale),
                LABEL,
            );
            if let Some(status) = &self.status {
                shadowed_text(
                    ui,
                    origin + vec2(12.0 * scale, 34.0 * scale),
                    Align::LEFT_TOP,
                    &shorten(status, 42),
                    Font::proportional(10.0 * scale),
                    WARNING,
                );
            }
            return;
        };

        if !hud.readout.valid {
            shadowed_text(
                ui,
                origin + vec2(12.0 * scale, 12.0 * scale),
                Align::LEFT_TOP,
                "not in an aircraft",
                Font::proportional(14.0 * scale),
                LABEL,
            );
            return;
        }

        for (index, indicator) in self.profile.indicators.iter().enumerate() {
            if !self.visible_flags.get(index).copied().unwrap_or(false) {
                continue;
            }
            let colour = self.display_colours.get(index).copied().unwrap_or(VALUE);
            let label = self
                .compiled
                .get(index)
                .map(|compiled| compiled.label.as_str())
                .unwrap_or("");
            let text = self
                .formatted_values
                .get(index)
                .map(String::as_str)
                .unwrap_or("—");
            draw_indicator(ui, origin, indicator, label, text, colour, scale);
        }

        #[cfg(feature = "text")]
        for (index, item) in self.profile.texts.iter().enumerate() {
            if !item.visible {
                continue;
            }
            let value = self
                .text_values
                .get(index)
                .map(String::as_str)
                .unwrap_or("");
            if value.is_empty() {
                continue;
            }
            let text = format!("{}{}{}", item.prefix, value, item.suffix);
            shadowed_text(
                ui,
                origin + vec2(item.x, item.y) * scale,
                Align::LEFT_TOP,
                &shorten(&text, 32),
                Font::proportional(item.size * scale),
                VALUE,
            );
        }

        if let Some(status) = &self.status {
            let y = origin.y + (self.profile.canvas.height - 13.0) * scale;
            shadowed_text(
                ui,
                pos2(origin.x + 12.0 * scale, y),
                Align::LEFT_CENTER,
                &shorten(status, 48),
                Font::proportional(10.0 * scale),
                WARNING,
            );
        }
    }

    /// Start the OCR worker only when the profile actually has a visible text
    /// indicator. The recognition model costs tens of megabytes, so people who
    /// only use normal HUD fields should not pay for it.
    #[cfg(feature = "text")]
    fn ensure_text_worker(&mut self) {
        if self.profile.texts.is_empty() {
            if let Some(worker) = self.text_worker.take() {
                worker.stop();
            }
            return;
        }
        if self.text_worker.is_some() {
            return;
        }
        if !self.profile.texts.iter().any(|text| text.visible) {
            return;
        }
        self.text_worker =
            crate::text::Worker::spawn(self.text_items.clone(), self.text_active.clone());
    }

    #[cfg(feature = "text")]
    fn sync_text_items(&mut self) {
        if let Ok(mut items) = self.text_items.lock() {
            *items = self.profile.texts.clone();
        }
    }

    /// Claim a pick request written by the settings window, freeze the game
    /// frame over the whole game window and let the user draw the rectangles.
    #[cfg(feature = "text")]
    fn pick_prefix(&self) -> &'static str {
        if self.config.language == wtaid_config::Language::English {
            "pick: "
        } else {
            "выбор области: "
        }
    }

    #[cfg(feature = "text")]
    fn poll_pick(&mut self, ui: &mut Ui<'_>) {
        if self.picker.is_some() {
            return;
        }
        let Some(request) = crate::pick::Request::take(&wtaid_config::pick_path()) else {
            return;
        };
        self.redraw = true;
        if request.profile != self.config.overlay.profile {
            return;
        }
        let Some(item) = self.profile.texts.get(request.index) else {
            return;
        };
        let Some(rect) = wtaid_game::rect() else {
            self.status = Some(if self.config.language == wtaid_config::Language::English {
                "pick: War Thunder is not running".to_string()
            } else {
                "выбор области: War Thunder не запущена".to_string()
            });
            return;
        };
        let picker =
            match crate::pick::Picker::start(ui, request.clone(), item, self.config.language) {
                Ok(picker) => picker,
                Err(error) => {
                    self.status = Some(format!("{}{}", self.pick_prefix(), shorten(&error, 60)));
                    return;
                }
            };
        let ppp = ui.pixels_per_point().max(0.1);
        let size = vec2(rect.width as f32 / ppp, rect.height as f32 / ppp);
        let position = pos2(rect.x as f32 / ppp, rect.y as f32 / ppp);
        self.picker_position = self.position;
        ui.set_click_through(false);
        ui.set_position(position);
        ui.set_size(size);
        // The window starts inactive; without focus Windows never sends Escape.
        ui.focus();
        let escape = HotKey::new(None, Code::Escape);
        if let Some(hotkeys) = self.hotkeys.as_mut() {
            if hotkeys.add(escape, Action::CancelPick) {
                self.picker_escape = Some(escape);
            }
        }
        self.picker = Some(picker);
        self.game_visible = true;
        ui.request_repaint();
    }

    #[cfg(feature = "text")]
    fn finish_picker(
        &mut self,
        ui: &mut Ui<'_>,
        index: usize,
        search: [u32; 4],
        anchor: wtaid_glyphs::Anchor,
        window_size: [u32; 2],
    ) {
        let anchor_path = wtaid_config::anchor_path(&anchor.name);
        if let Err(error) = anchor.save(&anchor_path) {
            self.status = Some(if self.config.language == wtaid_config::Language::English {
                format!("pick: cannot save the anchor: {error}")
            } else {
                format!("выбор области: якорь не сохранён: {error}")
            });
        }
        if let Some(item) = self.profile.texts.get_mut(index) {
            item.search = search;
            item.anchor = anchor.name.clone();
            item.visible = true;
            item.reference_width = window_size[0].max(16);
            item.reference_height = window_size[1].max(16);
        }
        self.profile.sanitise();
        // Write it here instead of through the save-on-a-timer path: that one
        // re-reads the file and keeps only the indicator positions, which would
        // throw the picked region away. The worker then has to start right away,
        // otherwise nothing reads the region until the overlay is restarted.
        match self.profile.save(&self.profile_path) {
            Ok(()) => {
                self.profile_mtime = modified(&self.profile_path);
                self.sync_text_items();
                self.ensure_text_worker();
            }
            Err(error) => eprintln!("wtaid: cannot save the profile: {error}"),
        }
        self.profile_dirty = false;
        self.status = Some(format!(
            "{}anchor {} saved",
            self.pick_prefix(),
            anchor.name
        ));
        self.close_picker(ui);
    }

    #[cfg(feature = "text")]
    fn close_picker(&mut self, ui: &mut Ui<'_>) {
        if let Some(key) = self.picker_escape.take() {
            if let Some(hotkeys) = self.hotkeys.as_mut() {
                hotkeys.remove(key);
            }
        }
        let position = self.picker_position.take().or(self.position);
        if let Some(position) = position {
            let size = self.current_window_size();
            ui.set_position(position);
            ui.set_size(size);
        }
        ui.set_click_through(!self.interactive && self.config.overlay.click_through);
        // Give the game focus back so it resumes after a cancelled pick.
        let _ = wtaid_game::focus();
        self.picker = None;
        self.redraw = true;
        ui.request_repaint();
    }

    #[cfg(feature = "text")]
    fn drain_text(&mut self) {
        while let Some((index, value)) = self
            .text_worker
            .as_ref()
            .and_then(crate::text::Worker::try_recv)
        {
            if !self.text_flying {
                continue;
            }
            if let Some(slot) = self.text_values.get_mut(index) {
                if *slot != value {
                    *slot = value;
                    self.redraw = true;
                }
            }
        }
    }

    /// Hide the overlay while War Thunder is minimized or in the background and
    /// show it again when the game comes back. The worker thread posts the
    /// state; this only reads the last value, so a hung process on the other
    /// side can never freeze the HUD.
    fn poll_game_window(&mut self, ui: &mut Ui<'_>) {
        if !self.config.overlay.hide_when_minimized || self.draggable() {
            // Setting the HUD up takes the focus away from the game; do not
            // hide while the user is working with the overlay.
            if !self.game_visible {
                self.game_visible = true;
                self.redraw = true;
                ui.request_repaint();
            }
            return;
        }
        let Some(receiver) = &self.game_rx else {
            return;
        };
        let mut latest = None;
        while let Ok(state) = receiver.try_recv() {
            latest = Some(state);
        }
        let Some(Some(visible)) = latest else {
            return;
        };
        if visible != self.game_visible {
            // Hiding the OS window would stop the frame loop from running and
            // the check could never bring the HUD back. Stop drawing instead:
            // the window stays transparent and click-through, the loop keeps
            // running, and the next state shows the HUD again.
            self.game_visible = visible;
            self.redraw = true;
            ui.request_repaint();
        }
    }

    fn picking(&self) -> bool {
        #[cfg(feature = "text")]
        {
            self.picker.is_some()
        }
        #[cfg(not(feature = "text"))]
        {
            false
        }
    }

    fn tick(&mut self, ui: &mut Ui<'_>) {
        #[cfg(feature = "text")]
        self.drain_text();
        self.drain();
        self.drain_hotkeys(ui);
        self.check_files(ui);
        self.bind_aircraft(ui);
        self.update_smoothing();
        self.update_alerts();
        if !self.picking() {
            self.handle_drag(ui);
        }
        self.move_indicators();
        if self.monitors.refresh() {
            let fit = self.monitors.fit_for(self.profile.canvas);
            if (fit - self.monitor_fit).abs() > 1e-4 {
                self.monitor_fit = fit;
                self.resize_to_canvas(ui);
            }
        }
        self.keep_on_screen(ui);
        self.flush_profile();
        self.flush_position();
        self.heartbeat();
    }
}

impl Overlay {
    /// One frame: poll, apply config changes, then draw only if something
    /// visible changed (or the user is interacting directly).
    fn frame(&mut self, ui: &mut Ui<'_>) -> FrameRequest {
        // The picker cancels on Escape itself; the same key press must not also
        // quit the overlay, so the state is read before the frame is processed.
        let picking = self.picking();

        self.poll_game_window(ui);
        self.tick(ui);

        if !picking && ui.input().escape_pressed && self.draggable() {
            ui.close();
        }

        // Redraw at the configured HUD rate; 50 Hz keeps movement smooth
        // without busy-waiting, lower saves power.
        let refresh_hz = self.config.overlay.refresh_hz.clamp(10.0, 120.0);
        ui.set_frame_interval(Duration::from_secs_f64(1.0 / refresh_hz));
        if !self.redraw && !picking && !self.draggable() {
            return FrameRequest::Skip;
        }
        self.draw(ui);
        self.redraw = false;
        FrameRequest::Draw
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.sound.stop_all_loops();
        if self.profile_dirty {
            self.save_profile();
        }
        self.save_window_state();
        let _ = fs::remove_file(&self.heartbeat);
    }
}

/// Copy the overlay's indicator positions into a freshly loaded profile.
fn merge_positions(disk: &mut Profile, live: &Profile) {
    if disk.indicators.len() == live.indicators.len() {
        for (target, source) in disk.indicators.iter_mut().zip(&live.indicators) {
            target.x = source.x;
            target.y = source.y;
        }
    }
}

/// Whether a frame looks like an aircraft in play.
///
/// `/state` `valid` is authoritative when the frame has it, but some game
/// builds keep it true in the hangar with a zeroed aircraft. A frame with the
/// landing gear fully extended and empty tanks is therefore treated as parked
/// as well. Airspeed is not used: in the hangar it can jitter between 0 and
/// 1 m/s and slip past a zero-speed check. A stationary aircraft on the runway
/// still has fuel and stays visible when the gear is down.
fn is_flying(readout: &Readout) -> bool {
    if !readout.valid {
        return false;
    }
    match (readout.gear_percent, readout.fuel_kg) {
        (Some(gear), Some(fuel)) => !((gear - 100.0).abs() < 0.5 && fuel <= 0.01),
        _ => true,
    }
}

/// Draw one profile indicator at its canvas position.
fn draw_indicator(
    ui: &mut Ui<'_>,
    origin: Pos2,
    indicator: &Indicator,
    label: &str,
    text: &str,
    colour: Color,
    scale: f32,
) {
    let size = indicator.size * scale;
    let x = origin.x + indicator.x * scale;
    // Labels use Segoe UI and values use Consolas: their layout boxes have
    // different heights, so centring each box separately put the monospace
    // digits a few pixels above the label. Anchor every part of the row to one
    // shared baseline instead.
    let baseline = origin.y + (indicator.y + indicator.size * 0.7 + indicator.size * 0.35) * scale;
    let value_right = x + indicator.width * scale;

    shadowed_text(
        ui,
        pos2(x, baseline),
        Align::LEFT_BASELINE,
        label,
        Font::proportional(size),
        LABEL,
    );

    if !indicator.unit().is_empty() {
        shadowed_text(
            ui,
            pos2(value_right + 6.0 * scale, baseline),
            Align::LEFT_BASELINE,
            indicator.unit(),
            Font::proportional(size * 0.85),
            LABEL,
        );
    }

    shadowed_text(
        ui,
        pos2(value_right, baseline),
        Align::RIGHT_BASELINE,
        text,
        Font::monospace(size),
        colour,
    );
}

fn indicator_raw_value(
    indicator: &Indicator,
    compiled: Option<&CompiledIndicator>,
    readout: &Readout,
    fuel: &FuelStatus,
    dynamics: &Dynamics,
) -> Option<f64> {
    match (
        &indicator.expression,
        compiled.and_then(|compiled| compiled.value.as_ref()),
    ) {
        (Some(_), Some(Ok(expression))) => {
            expression.eval(&|name| Field::value_by_name(name, readout, fuel, dynamics))
        }
        (Some(_), _) => None,
        (None, _) => {
            indicator
                .field
                .value_for(readout, fuel, dynamics, usize::from(indicator.engine))
        }
    }
}

fn indicator_visible(
    indicator: &Indicator,
    compiled: Option<&CompiledIndicator>,
    displayed: Option<f64>,
    readout: &Readout,
    fuel: &FuelStatus,
    dynamics: &Dynamics,
) -> bool {
    if let Some(condition) = indicator.show_if_condition {
        return displayed.is_some_and(|value| condition.matches(value, indicator.show_if_value));
    }
    if indicator.show_if.is_none() {
        return true;
    }
    compiled
        .and_then(|compiled| compiled.show_if.as_ref())
        .and_then(|parsed| parsed.as_ref().ok())
        .and_then(|expression| {
            expression.eval_condition(&|name| Field::value_by_name(name, readout, fuel, dynamics))
        })
        .unwrap_or(true)
}

fn indicator_color_for(
    indicator: &Indicator,
    compiled: Option<&CompiledIndicator>,
    value: Option<f64>,
    readout: &Readout,
    fuel: &FuelStatus,
    dynamics: &Dynamics,
) -> Color {
    if let Some(compiled) = compiled {
        for (index, (rule, parsed)) in indicator.rules.iter().zip(&compiled.rules).enumerate() {
            let matched = match (&rule.when, parsed) {
                (Some(_), Some(Ok(expression))) => expression
                    .eval_condition(&|name| Field::value_by_name(name, readout, fuel, dynamics))
                    .unwrap_or(false),
                (Some(_), _) => false,
                (None, _) => value.is_some_and(|value| rule.condition.matches(value, rule.value)),
            };
            if matched {
                return compiled.rule_colors.get(index).copied().unwrap_or(VALUE);
            }
        }
        return compiled.base_color;
    }
    if let Some(colour) = indicator.value_color(value) {
        if let Some([red, green, blue]) = parse_color(colour) {
            return Color::rgb(red, green, blue);
        }
    }
    parsed_color(indicator.color.as_deref())
}

fn compile_source(source: &str) -> Result<Expression, String> {
    Expression::parse(source).map_err(|error| {
        eprintln!("wtaid: expression {source:?}: {error}");
        error.to_string()
    })
}

/// Text on a dark outline, so it stays readable over sky and ground without a
/// background box.
fn shadowed_text(ui: &mut Ui<'_>, pos: Pos2, align: Align, text: &str, font: Font, colour: Color) {
    // A whole-pixel outline, the same on every side: the old set of offsets had
    // an extra bottom-right copy and a fractional width, which made the shadow
    // look tilted and thicker on some indicators than on others.
    let ppp = ui.pixels_per_point().max(0.05);
    let outline = (font.size * ppp * 0.06).round().clamp(1.0, 3.0) / ppp;
    ui.shadowed_text(
        pos,
        align,
        text,
        font,
        colour,
        crate::ui::TextOutline {
            width: outline,
            colour: SHADOW,
        },
    );
}

fn shorten(text: &str, limit: usize) -> std::borrow::Cow<'_, str> {
    if text.chars().count() <= limit {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors(rects: &[(f32, f32, f32, f32)]) -> Monitors {
        Monitors {
            rects: rects
                .iter()
                .map(|&(x, y, width, height)| MonitorRect {
                    x,
                    y,
                    width,
                    height,
                })
                .collect(),
            primary: None,
            refreshed: Instant::now(),
        }
    }

    #[test]
    fn a_window_inside_the_monitor_is_left_alone() {
        let monitors = monitors(&[(0.0, 0.0, 1920.0, 1080.0)]);
        let position = pos2(100.0, 100.0);
        assert_eq!(monitors.clamp(position, vec2(200.0, 100.0), 1.0), position);
    }

    #[test]
    fn a_window_is_pulled_back_inside_the_monitor() {
        let monitors = monitors(&[(0.0, 0.0, 1920.0, 1080.0)]);
        assert_eq!(
            monitors.clamp(pos2(1900.0, 100.0), vec2(200.0, 100.0), 1.0),
            pos2(1720.0, 100.0)
        );
        assert_eq!(
            monitors.clamp(pos2(-50.0, -50.0), vec2(200.0, 100.0), 1.0),
            pos2(0.0, 0.0)
        );
    }

    #[test]
    fn a_second_monitor_keeps_its_global_coordinates() {
        let monitors = monitors(&[(0.0, 0.0, 1920.0, 1080.0), (1920.0, 0.0, 2560.0, 1440.0)]);
        assert_eq!(
            monitors.clamp(pos2(2000.0, 100.0), vec2(200.0, 100.0), 1.0),
            pos2(2000.0, 100.0)
        );
        assert_eq!(
            monitors.clamp(pos2(4400.0, 100.0), vec2(200.0, 100.0), 1.0),
            pos2(4280.0, 100.0)
        );
    }

    #[test]
    fn an_offscreen_window_snaps_to_the_nearest_monitor() {
        let monitors = monitors(&[(0.0, 0.0, 1920.0, 1080.0)]);
        assert_eq!(
            monitors.clamp(pos2(5000.0, 5000.0), vec2(200.0, 100.0), 1.0),
            pos2(1720.0, 980.0)
        );
    }

    #[test]
    fn dpi_scale_is_converted_before_clamping() {
        let monitors = monitors(&[(0.0, 0.0, 2560.0, 1440.0)]);
        assert_eq!(
            monitors.clamp(pos2(1200.0, 700.0), vec2(200.0, 100.0), 2.0),
            pos2(1080.0, 620.0)
        );
    }

    fn compiled(indicator: &Indicator) -> CompiledIndicator {
        CompiledIndicator::new(indicator)
    }

    #[test]
    fn formulas_conditions_and_expression_rules_work() {
        let fuel = FuelStatus::default();
        let dynamics = Dynamics::default();
        let mut readout = Readout {
            valid: true,
            ias_mps: Some(100.0),
            gear_percent: Some(0.0),
            load_factor: Some(9.0),
            ..Readout::default()
        };

        let mut indicator = Indicator::new(Field::IasKmh, 0.0, 0.0);
        indicator.expression = Some("ias_kmh / 2".to_string());
        let compiled_value = compiled(&indicator);
        assert_eq!(
            indicator_raw_value(
                &indicator,
                Some(&compiled_value),
                &readout,
                &fuel,
                &dynamics
            ),
            Some(180.0)
        );

        indicator.show_if = Some("gear_percent > 0".to_string());
        let compiled_value = compiled(&indicator);
        assert!(!indicator_visible(
            &indicator,
            Some(&compiled_value),
            None,
            &readout,
            &fuel,
            &dynamics
        ));
        readout.gear_percent = Some(50.0);
        assert!(indicator_visible(
            &indicator,
            Some(&compiled_value),
            None,
            &readout,
            &fuel,
            &dynamics
        ));

        let mut indicator = Indicator::new(Field::LoadFactor, 0.0, 0.0);
        indicator.rules = vec![wtaid_hud::Rule::when("load_factor > 8", "#ff5555")];
        let compiled_value = compiled(&indicator);
        assert_eq!(
            indicator_color_for(
                &indicator,
                Some(&compiled_value),
                Some(9.0),
                &readout,
                &fuel,
                &dynamics
            ),
            Color::rgb(255, 85, 85)
        );
        readout.load_factor = Some(2.0);
        assert_eq!(
            indicator_color_for(
                &indicator,
                Some(&compiled_value),
                Some(2.0),
                &readout,
                &fuel,
                &dynamics
            ),
            VALUE
        );
    }

    #[test]
    fn saving_positions_keeps_the_other_profile_edits() {
        let mut disk = Profile::default();
        disk.alerts.push(wtaid_hud::Alert::threshold(1, 5.0));
        let mut live = disk.clone();
        live.alerts.clear();
        live.indicators[0].x = 42.0;
        merge_positions(&mut disk, &live);
        assert_eq!(disk.indicators[0].x, 42.0);
        assert_eq!(disk.alerts.len(), 1);
        assert_eq!(disk.alerts[0].indicator, Some(1));
    }

    #[test]
    fn a_show_if_threshold_reads_the_indicator_value() {
        let fuel = FuelStatus::default();
        let dynamics = Dynamics::default();
        let readout = Readout {
            valid: true,
            ias_mps: Some(100.0),
            ..Readout::default()
        };
        let mut indicator = Indicator::new(Field::IasKmh, 0.0, 0.0);
        indicator.show_if_condition = Some(wtaid_hud::Condition::Above);
        indicator.show_if_value = 400.0;
        let compiled_value = compiled(&indicator);

        assert!(!indicator_visible(
            &indicator,
            Some(&compiled_value),
            Some(360.0),
            &readout,
            &fuel,
            &dynamics
        ));
        indicator.show_if_value = 300.0;
        assert!(indicator_visible(
            &indicator,
            Some(&compiled_value),
            Some(360.0),
            &readout,
            &fuel,
            &dynamics
        ));
    }

    #[test]
    fn parked_frames_are_not_flying() {
        let mut readout = Readout {
            valid: true,
            gear_percent: Some(100.0),
            fuel_kg: Some(0.0),
            ..Readout::default()
        };
        assert!(!is_flying(&readout));

        // Speed jitter in the hangar must not defeat the check.
        readout.ias_mps = Some(1.0);
        assert!(!is_flying(&readout));

        readout.fuel_kg = Some(1000.0);
        assert!(is_flying(&readout));

        readout.fuel_kg = Some(0.0);
        readout.gear_percent = Some(0.0);
        assert!(is_flying(&readout));

        readout.gear_percent = None;
        assert!(is_flying(&readout));

        readout.valid = false;
        assert!(!is_flying(&readout));
    }

    #[test]
    fn long_messages_are_shortened() {
        assert_eq!(shorten("replay finished", 42), "replay finished");
        assert_eq!(shorten("abcdefghij", 4), "abcd…");
    }
}
