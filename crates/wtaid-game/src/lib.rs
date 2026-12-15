//! Whether the game window is on screen.
//!
//! The overlay is always-on-top and click-through, so when War Thunder is
//! minimized it would float over the desktop with nothing to point at. The
//! overlay asks this crate every half second and hides itself while the game is
//! minimized.
//!
//! Only window state is read here, never pixels or memory.
//!
//! Matching by title alone was not enough in practice: the client runs as
//! `aces.exe` and its windows are called `War Thunder` and `War Thunder Client`.
//! The check therefore enumerates every top-level window, matches the title or
//! the process image name, and asks `IsIconic` about the largest match. Hidden
//! and minimized windows are included, which a capture-oriented window list
//! would drop.

/// Default part of the game window title.
pub const GAME_WINDOW_TITLE: &str = "War Thunder";

/// Where the game window is right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameState {
    /// The window exists but is minimized.
    pub minimized: bool,
    /// The window is the foreground window.
    pub foreground: bool,
}

/// The game window's state, or `None` when the game is not running (or on
/// builds for other platforms).
#[must_use]
pub fn state() -> Option<GameState> {
    platform::state()
}

/// Whether the overlay should be visible: the game is running, not minimized
/// and in the foreground.
///
/// A borderless game is not minimized by alt-tab, so `IsIconic` alone misses
/// exactly the case where the HUD would float over another application.
#[must_use]
pub fn is_active() -> Option<bool> {
    state().map(GameState::overlay_visible)
}

/// Bring the game window to the foreground. Used after the in-game picker so
/// the game resumes with focus. Returns `false` when the game is not running or
/// Windows refuses the request.
pub fn focus() -> bool {
    platform::focus()
}

impl GameState {
    /// The overlay is visible only while the game is running, not minimized and
    /// in the foreground.
    #[must_use]
    pub fn overlay_visible(self) -> bool {
        !self.minimized && self.foreground
    }
}

/// The game window's screen rectangle, in physical pixels. This matches the
/// area a captured window image covers, so overlays can align with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameRect {
    /// Left edge on the virtual desktop.
    pub x: i32,
    /// Top edge on the virtual desktop.
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Where the game window sits on the desktop, or `None` when it is not
/// running.
#[must_use]
pub fn rect() -> Option<GameRect> {
    platform::rect()
}

/// One top-level window, for the `window` diagnostic command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// Window title, as the system reports it.
    pub title: String,
    /// Process image name, lower case, e.g. `aces.exe`.
    pub process: String,
    /// Whether the window is minimized.
    pub minimized: bool,
    /// Window area in pixels, used to prefer the game window over its launcher.
    pub area: i64,
}

/// Every top-level window, including hidden and minimized ones.
#[must_use]
pub fn windows() -> Vec<WindowInfo> {
    platform::windows()
}

/// Whether a process image name belongs to the game.
///
/// War Thunder runs as `aces.exe`; the launcher group is called "War Thunder
/// Client" but the images are `aces.exe` and `warthunder*`.
#[must_use]
pub fn matches_process(process: &str) -> bool {
    let process = process.trim().to_lowercase();
    process == "aces.exe" || process.contains("warthunder") || process.contains("war_thunder")
}

/// Whether a window belongs to the game: by process image, or by title as a
/// fallback for a renamed binary.
#[must_use]
pub fn matches_window(title: &str, process: &str) -> bool {
    matches_process(process) || title.to_lowercase().contains("war thunder")
}

#[cfg(windows)]
mod platform {
    use std::collections::HashMap;

    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH, RECT, TRUE, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
        SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, SetForegroundWindow,
    };
    use windows::core::BOOL;
    use windows::core::PWSTR;

    use crate::{GameRect, GameState, WindowInfo, matches_process};

    struct Candidate {
        hwnd: HWND,
        area: i64,
        minimized: bool,
        rect: (i32, i32, u32, u32),
    }

    /// Passed to `EnumWindows` through `LPARAM`.
    struct Search {
        candidates: Vec<Candidate>,
        /// Process image names by PID for this enumeration. Most top-level
        /// windows belong to a handful of processes; opening each process once
        /// avoids hundreds of syscalls per poll.
        processes: HashMap<u32, String>,
    }

    pub(super) fn windows() -> Vec<WindowInfo> {
        let mut items: Vec<WindowInfo> = Vec::new();
        let pointer = &mut items as *mut Vec<WindowInfo>;
        // SAFETY: the callback only touches the vector behind `pointer`, which
        // outlives the enumeration.
        unsafe {
            let _ = EnumWindows(Some(collect_all), LPARAM(pointer as isize));
        }
        items
    }

    unsafe extern "system" fn collect_all(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points at the vector created in `windows`.
        let items = unsafe { &mut *(lparam.0 as *mut Vec<WindowInfo>) };
        let mut rect = RECT::default();
        // SAFETY: a live window handle and a valid output struct.
        let area = unsafe {
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top)
            } else {
                0
            }
        };
        items.push(WindowInfo {
            title: window_title(hwnd),
            process: process_name(hwnd),
            // SAFETY: a live window handle.
            minimized: unsafe { IsIconic(hwnd) }.as_bool(),
            area,
        });
        TRUE
    }

    pub(super) fn rect() -> Option<GameRect> {
        let mut search = Search {
            candidates: Vec::new(),
            processes: HashMap::new(),
        };
        let pointer = &mut search as *mut Search;
        // SAFETY: the callback only touches the `Search` behind `pointer`, which
        // outlives the enumeration.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(pointer as isize));
        }
        search
            .candidates
            .into_iter()
            .max_by_key(|candidate| candidate.area)
            .map(|candidate| GameRect {
                x: candidate.rect.0,
                y: candidate.rect.1,
                width: candidate.rect.2,
                height: candidate.rect.3,
            })
    }

    pub(super) fn focus() -> bool {
        let mut search = Search {
            candidates: Vec::new(),
            processes: HashMap::new(),
        };
        let pointer = &mut search as *mut Search;
        // SAFETY: the callback only touches the `Search` behind `pointer`, which
        // outlives the enumeration.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(pointer as isize));
        }
        let Some(best) = search
            .candidates
            .into_iter()
            .max_by_key(|candidate| candidate.area)
        else {
            return false;
        };
        // SAFETY: a live window handle; the overlay is the foreground process
        // when the picker closes, so Windows permits the switch.
        unsafe { SetForegroundWindow(best.hwnd).as_bool() }
    }

    pub(super) fn state() -> Option<GameState> {
        // Fast path while playing: the game is normally the foreground window,
        // so one process lookup replaces a full window enumeration.
        // SAFETY: plain Win32 queries on the foreground handle.
        let foreground_hwnd = unsafe { GetForegroundWindow() };
        if !foreground_hwnd.0.is_null()
            && !unsafe { IsIconic(foreground_hwnd) }.as_bool()
            && matches_process(&process_name(foreground_hwnd))
        {
            return Some(GameState {
                minimized: false,
                foreground: true,
            });
        }
        let mut search = Search {
            candidates: Vec::new(),
            processes: HashMap::new(),
        };
        let pointer = &mut search as *mut Search;
        // SAFETY: the callback only touches the `Search` behind `pointer`, which
        // outlives the enumeration, and every Win32 call is on a live window.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(pointer as isize));
        }
        let best = search
            .candidates
            .into_iter()
            .max_by_key(|candidate| candidate.area)?;
        // SAFETY: a plain query, no cross-process message.
        let foreground = unsafe { GetForegroundWindow() } == best.hwnd;
        Some(GameState {
            minimized: best.minimized,
            foreground,
        })
    }

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points at the `Search` created in `is_minimized`,
        // which outlives the enumeration.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        // Process names only: GetWindowText sends WM_GETTEXT into another
        // process and waits forever if that process hangs, which would freeze
        // the overlay.
        let process = window_process(hwnd, &mut search.processes);
        if !matches_process(&process) {
            return TRUE;
        }
        let mut rect = RECT::default();
        // SAFETY: a live window handle and a valid output struct.
        let area = unsafe {
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top)
            } else {
                0
            }
        };
        // A captured window image covers the DWM extended frame bounds (the
        // visible window, not its invisible resize border), so the picker has to
        // sit exactly there for a picked rectangle to line up with the frame.
        let mut bounds = RECT::default();
        // SAFETY: a live window handle and a valid output struct.
        let game_rect = unsafe {
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut bounds).cast(),
                u32::try_from(std::mem::size_of::<RECT>()).unwrap_or(16),
            )
            .is_ok()
            {
                (
                    bounds.left,
                    bounds.top,
                    u32::try_from(bounds.right - bounds.left).unwrap_or(0),
                    u32::try_from(bounds.bottom - bounds.top).unwrap_or(0),
                )
            } else {
                (
                    rect.left,
                    rect.top,
                    u32::try_from(rect.right - rect.left).unwrap_or(0),
                    u32::try_from(rect.bottom - rect.top).unwrap_or(0),
                )
            }
        };
        search.candidates.push(Candidate {
            hwnd,
            area,
            rect: game_rect,
            // SAFETY: a live window handle.
            minimized: unsafe { IsIconic(hwnd) }.as_bool(),
        });
        TRUE
    }

    fn window_title(hwnd: HWND) -> String {
        const WM_GETTEXT: u32 = 0x000D;
        let mut buffer = [0_u16; 512];
        let mut copied = 0_usize;
        // SAFETY: a live window handle, a valid buffer and a timeout: a hung
        // process cannot block the caller.
        let result = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETTEXT,
                WPARAM(buffer.len()),
                LPARAM(buffer.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                30,
                Some(&mut copied),
            )
        };
        if result.0 == 0 || copied == 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..copied.min(buffer.len())])
    }

    fn window_process(hwnd: HWND, cache: &mut HashMap<u32, String>) -> String {
        let mut pid = 0_u32;
        // SAFETY: a live window handle and a valid output slot.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return String::new();
        }
        if let Some(name) = cache.get(&pid) {
            return name.clone();
        }
        let name = process_name_for_pid(pid);
        cache.insert(pid, name.clone());
        name
    }

    fn process_name(hwnd: HWND) -> String {
        let mut pid = 0_u32;
        // SAFETY: a live window handle and a valid output slot.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            String::new()
        } else {
            process_name_for_pid(pid)
        }
    }

    fn process_name_for_pid(pid: u32) -> String {
        // SAFETY: opening a process for a query needs no special rights.
        let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return String::new();
        };
        let mut buffer = [0_u16; MAX_PATH as usize];
        let mut size = buffer.len() as u32;
        // SAFETY: the buffer and its size are valid for the duration of the call.
        let result = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        };
        // SAFETY: the handle came from `OpenProcess` and is closed once.
        unsafe {
            let _ = CloseHandle(process);
        }
        if result.is_err() || size == 0 {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        path.rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_lowercase()
    }
}

#[cfg(not(windows))]
mod platform {
    use crate::{GameRect, GameState, WindowInfo};

    pub(super) fn rect() -> Option<GameRect> {
        // Window geometry is only read on Windows for now.
        None
    }

    pub(super) fn state() -> Option<GameState> {
        // Window state is only read on Windows for now.
        None
    }

    pub(super) fn focus() -> bool {
        false
    }

    pub(super) fn windows() -> Vec<WindowInfo> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlay_shows_only_for_an_active_game() {
        let active = GameState {
            minimized: false,
            foreground: true,
        };
        assert!(active.overlay_visible());
        assert!(
            !GameState {
                minimized: true,
                ..active
            }
            .overlay_visible()
        );
        assert!(
            !GameState {
                foreground: false,
                ..active
            }
            .overlay_visible()
        );
    }

    #[test]
    fn the_game_is_recognised_by_process_or_title() {
        assert!(matches_process("aces.exe"));
        assert!(matches_process("WarThunder.exe"));
        assert!(matches_window("War Thunder", "aces.exe"));
        assert!(matches_window("War Thunder Client", "launcher.exe"));
        assert!(matches_window("Localized title", "WarThunder.exe"));
        assert!(!matches_window("Discord", "discord.exe"));
        assert!(!matches_process("discord.exe"));
    }
}
