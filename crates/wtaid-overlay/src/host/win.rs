//! The Windows host: a borderless popup window composited with Direct2D and
//! DirectComposition.
//!
//! The window has no redirection bitmap: DirectComposition shows a swap chain
//! with premultiplied alpha, so the HUD is drawn per pixel over the game with
//! no colour key, no layered-window blend and no DWM blur behind. A timer-free
//! message loop renders at the HUD rate and wakes on input.
//!
//! Everything in this module is Win32, Direct3D 11, Direct2D, DirectWrite and
//! DirectComposition interop; the rest of the crate stays safe Rust.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HBRUSH, PAINTSTRUCT};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::host::{FrameRequest, Options};
use crate::ui::{
    Align, Backend, Color, Family, Font, Image, Input, Painter, Pos2, Rect, Stroke, TextOutline,
    Ui, Vec2, pos2, vec2,
};

/// The default frame interval, replaced by the HUD rate on the first frame.
const DEFAULT_INTERVAL: Duration = Duration::from_millis(20);

/// Not in the generated bindings; documented by WinUser.h.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// A bitmap owned by the Direct2D device context.
#[derive(Clone)]
pub struct Bitmap(ID2D1Bitmap1);

impl std::fmt::Debug for Bitmap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Direct2D bitmap")
    }
}

/// Runs the overlay window until it closes.
///
/// # Errors
///
/// Propagates window, device and compositor creation errors.
pub fn run<F>(options: Options, mut frame: F) -> anyhow::Result<()>
where
    F: FnMut(&mut Ui<'_>) -> FrameRequest,
{
    let _period = TimerPeriod::new();
    let mut window = Window::create(&options)?;
    let (width, height) = window.physical_size();
    let mut renderer = Renderer::new(window.hwnd(), width, height)?;
    let mut deadline = Instant::now();
    // True while the previously presented frame had visible HUD content.
    // A hidden frame draws nothing, so the surface is left alone; only the
    // transition from visible to hidden needs one transparent present.
    let mut had_content = false;

    loop {
        window.pump();
        if window.quit() {
            break;
        }
        if Instant::now() >= deadline || window.repaint_requested() {
            window.clear_repaint();
            let (width, height) = window.physical_size();
            if let Err(error) = renderer.ensure_size(width, height) {
                eprintln!("wtaid: cannot resize the overlay surface: {error}");
            }
            renderer.prepare(window.pixels_per_point());
            let input = window.take_input();
            let request = {
                let mut ui = Ui::new(&mut window, &mut renderer, input);
                frame(&mut ui)
            };
            if request == FrameRequest::Skip && !renderer.started() {
                // Nothing changed and nothing was drawn: leave the last
                // presented frame alone and wait for the next tick.
                deadline = Instant::now() + window.frame_interval();
                continue;
            }
            let presented = match renderer.finish() {
                Ok(presented) => presented,
                // A lost device (driver update, GPU reset, a remote session
                // starting) has to be rebuilt, not retried.
                Err(error) => {
                    eprintln!("wtaid: cannot present the overlay frame: {error}");
                    match Renderer::new(window.hwnd(), width, height) {
                        Ok(fresh) => renderer = fresh,
                        Err(error) => {
                            eprintln!("wtaid: cannot rebuild the overlay renderer: {error}");
                        }
                    }
                    had_content = false;
                    deadline = Instant::now() + window.frame_interval();
                    continue;
                }
            };
            if had_content && !presented {
                // The HUD just became hidden: present one empty frame so the
                // old numbers disappear instead of staying frozen on screen.
                if let Err(error) = renderer.clear_and_present() {
                    eprintln!("wtaid: cannot clear the overlay frame: {error}");
                }
            }
            had_content = presented;
            deadline = Instant::now() + window.frame_interval();
        }
        window.wait_until(deadline);
    }
    Ok(())
}

/// Raise the timer resolution while the overlay runs, so a 50 Hz frame
/// interval is honoured instead of being rounded up to the 15.6 ms tick.
struct TimerPeriod;

impl TimerPeriod {
    fn new() -> Self {
        unsafe {
            timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for TimerPeriod {
    fn drop(&mut self) {
        unsafe {
            timeEndPeriod(1);
        }
    }
}

/// A drag in progress: where the cursor and the window were when it started.
#[derive(Clone, Copy, Debug)]
struct Drag {
    cursor: POINT,
    origin: RECT,
}

/// State shared with the window procedure.
struct WindowState {
    input: Input,
    quit: bool,
    repaint: bool,
    click_through: bool,
    dragging: Option<Drag>,
    ppp: f32,
    frame_interval: Duration,
    /// Cached bounds, refreshed on window messages instead of every frame.
    client_width: u32,
    client_height: u32,
    outer_left: i32,
    outer_top: i32,
}

impl WindowState {
    fn new(click_through: bool, ppp: f32) -> Self {
        Self {
            input: Input::default(),
            quit: false,
            repaint: false,
            click_through,
            dragging: None,
            ppp,
            frame_interval: DEFAULT_INTERVAL,
            client_width: 1,
            client_height: 1,
            outer_left: 0,
            outer_top: 0,
        }
    }
}

/// Read the window size and position once after a bounds-changing call.
fn refresh_bounds(hwnd: HWND, state: &mut WindowState) {
    let mut client = RECT::default();
    let mut outer = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
        let _ = GetWindowRect(hwnd, &mut outer);
    }
    if client.right > client.left && client.bottom > client.top {
        state.client_width = (client.right - client.left) as u32;
        state.client_height = (client.bottom - client.top) as u32;
    }
    state.outer_left = outer.left;
    state.outer_top = outer.top;
}

/// The overlay window.
pub struct Window {
    hwnd: HWND,
    /// Owns the state the window procedure reaches through `GWLP_USERDATA`.
    /// Boxed so its address survives a move of [`Window`].
    state: Box<WindowState>,
}

impl Window {
    /// Create the window without taking focus from the game.
    fn create(options: &Options) -> anyhow::Result<Self> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let instance = unsafe { GetModuleHandleW(None) }.context("no module handle")?;
        let class = w!("WTAID.Overlay");
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        let window_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: HINSTANCE(instance.0),
            hIcon: HICON::default(),
            hCursor: cursor,
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: class,
            hIconSm: HICON::default(),
        };
        unsafe {
            RegisterClassExW(&window_class);
        }

        // The monitor DPI is only known once the window exists, so the first
        // rectangle is placed with the system DPI and corrected right after.
        let ppp = {
            let system = unsafe { GetDpiForWindow(HWND::default()) };
            if system == 0 {
                1.0
            } else {
                system as f32 / 96.0
            }
        };
        let state = Box::new(WindowState::new(options.click_through, ppp));
        let x = (options.position.x * ppp).round() as i32;
        let y = (options.position.y * ppp).round() as i32;
        let width = (options.size.x * ppp).round().max(1.0) as i32;
        let height = (options.size.y * ppp).round().max(1.0) as i32;

        let mut style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        if options.click_through {
            // Win32 only passes the mouse to the window below for a layered
            // window; the composition surface is unaffected.
            style |= WS_EX_TRANSPARENT | WS_EX_LAYERED;
        }
        let title: Vec<u16> = options
            .title
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hwnd = unsafe {
            CreateWindowExW(
                style,
                class,
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(HINSTANCE(instance.0)),
                Some(&*state as *const WindowState as *const c_void),
            )
        }
        .context("cannot create the overlay window")?;

        let mut window = Self { hwnd, state };
        window.refresh_dpi();
        // The window knows its monitor DPI only now; place it again so the
        // rectangle is right on a scaled monitor and not in 96 DPI points.
        let ppp = window.pixels_per_point();
        let x = (options.position.x * ppp).round() as i32;
        let y = (options.position.y * ppp).round() as i32;
        let width = (options.size.x * ppp).round().max(1.0) as i32;
        let height = (options.size.y * ppp).round().max(1.0) as i32;
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        refresh_bounds(window.hwnd, &mut window.state);
        Ok(window)
    }

    fn hwnd(&self) -> HWND {
        self.hwnd
    }

    fn refresh_dpi(&mut self) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi > 0 {
            self.state.ppp = dpi as f32 / 96.0;
        }
    }

    fn physical_size(&self) -> (u32, u32) {
        (
            self.state.client_width.max(1),
            self.state.client_height.max(1),
        )
    }

    /// Drain the window messages. Returns with `quit` set when the loop ends.
    fn pump(&mut self) {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    self.state.quit = true;
                    return;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// Sleep until `deadline`, or until a message arrives.
    fn wait_until(&mut self, deadline: Instant) {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, 100) as u32;
        unsafe {
            MsgWaitForMultipleObjectsEx(None, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }

    fn quit(&self) -> bool {
        self.state.quit
    }

    fn repaint_requested(&self) -> bool {
        self.state.repaint
    }

    fn clear_repaint(&mut self) {
        self.state.repaint = false;
    }

    fn frame_interval(&self) -> Duration {
        self.state.frame_interval
    }

    /// The input snapshot for one frame; the edge flags reset here.
    fn take_input(&mut self) -> Input {
        let input = self.state.input;
        self.state.input.primary_pressed = false;
        self.state.input.primary_released = false;
        self.state.input.secondary_clicked = false;
        self.state.input.escape_pressed = false;
        input
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Backend for Window {
    fn pixels_per_point(&self) -> f32 {
        if self.state.ppp.is_finite() && self.state.ppp > 0.0 {
            self.state.ppp
        } else {
            1.0
        }
    }

    fn client_size(&self) -> Vec2 {
        let (width, height) = self.physical_size();
        let ppp = self.pixels_per_point();
        vec2(width as f32 / ppp, height as f32 / ppp)
    }

    fn outer_position(&self) -> Option<Pos2> {
        let ppp = self.pixels_per_point();
        Some(pos2(
            self.state.outer_left as f32 / ppp,
            self.state.outer_top as f32 / ppp,
        ))
    }

    fn set_position(&mut self, position: Pos2) {
        let ppp = self.pixels_per_point();
        let x = (position.x * ppp).round() as i32;
        let y = (position.y * ppp).round() as i32;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        refresh_bounds(self.hwnd, &mut self.state);
    }

    fn set_size(&mut self, size: Vec2) {
        let ppp = self.pixels_per_point();
        let width = (size.x * ppp).round().max(1.0) as i32;
        let height = (size.y * ppp).round().max(1.0) as i32;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        refresh_bounds(self.hwnd, &mut self.state);
        self.state.repaint = true;
    }

    fn set_click_through(&mut self, on: bool) {
        if on == self.state.click_through {
            return;
        }
        self.state.click_through = on;
        unsafe {
            let mut style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let transparent = WS_EX_TRANSPARENT.0 as isize;
            let layered = WS_EX_LAYERED.0 as isize;
            if on {
                style |= transparent | layered;
            } else {
                style &= !(transparent | layered);
            }
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style);
        }
    }

    fn start_drag(&mut self) {
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
            let _ = GetWindowRect(self.hwnd, &mut rect);
            SetCapture(self.hwnd);
        }
        self.state.dragging = Some(Drag {
            cursor,
            origin: rect,
        });
    }

    fn focus(&mut self) {
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
        }
    }

    fn close(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn request_repaint(&mut self) {
        self.state.repaint = true;
    }

    fn set_frame_interval(&mut self, interval: Duration) {
        self.state.frame_interval =
            interval.clamp(Duration::from_millis(4), Duration::from_secs(1));
    }
}

/// The state stored for `hwnd`, for the window procedure to use.
///
/// # Safety
///
/// The pointer is the boxed [`WindowState`] passed to `CreateWindowExW`, so it
/// stays valid until [`Window`] is dropped. Windows only calls the window
/// procedure from the thread that owns the window, which is also the thread
/// that owns the box, so no two references exist at the same time.
unsafe fn state_of(hwnd: HWND) -> Option<&'static mut WindowState> {
    let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState;
    unsafe { pointer.as_mut() }
}

/// Client coordinates from a mouse message, in physical pixels.
fn client_point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xffff) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_NCCREATE => {
                let create = lparam.0 as *const CREATESTRUCTW;
                if !create.is_null() {
                    let state = (*create).lpCreateParams as isize;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state);
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_MOUSEMOVE => {
                if let Some(state) = state_of(hwnd) {
                    let point = client_point(lparam);
                    let ppp = state.ppp.max(0.1);
                    state.input.pointer_pos =
                        Some(pos2(point.x as f32 / ppp, point.y as f32 / ppp));
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);

                    if let Some(drag) = state.dragging {
                        let mut cursor = POINT::default();
                        let _ = GetCursorPos(&mut cursor);
                        let left = drag.origin.left + (cursor.x - drag.cursor.x);
                        let top = drag.origin.top + (cursor.y - drag.cursor.y);
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            left,
                            top,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        state.outer_left = left;
                        state.outer_top = top;
                    }
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if let Some(state) = state_of(hwnd) {
                    state.input.pointer_pos = None;
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                if let Some(state) = state_of(hwnd) {
                    state.input.primary_down = true;
                    state.input.primary_pressed = true;
                    state.repaint = true;
                }
                SetCapture(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if let Some(state) = state_of(hwnd) {
                    state.input.primary_down = false;
                    state.input.primary_released = true;
                    state.dragging = None;
                    state.repaint = true;
                }
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                if let Some(state) = state_of(hwnd) {
                    state.input.secondary_clicked = true;
                    state.repaint = true;
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if wparam.0 == VK_ESCAPE.0 as usize
                    && let Some(state) = state_of(hwnd)
                {
                    state.input.escape_pressed = true;
                    state.repaint = true;
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_DPICHANGED => {
                if let Some(state) = state_of(hwnd) {
                    let dpi = (wparam.0 & 0xffff) as u32;
                    if dpi > 0 {
                        state.ppp = dpi as f32 / 96.0;
                    }
                    state.repaint = true;
                }
                let suggested = lparam.0 as *const RECT;
                if !suggested.is_null() {
                    let rect = *suggested;
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                LRESULT(0)
            }
            WM_WINDOWPOSCHANGED => {
                if let Some(state) = state_of(hwnd) {
                    refresh_bounds(hwnd, state);
                    state.repaint = true;
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_CLOSE => {
                if let Some(state) = state_of(hwnd) {
                    state.quit = true;
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// A solid brush reused across frames.
type Brush = ID2D1SolidColorBrush;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FormatKey {
    family: Family,
    size: u32,
}

/// Direct3D 11 device, DirectComposition swap chain and Direct2D drawing.
struct Renderer {
    swapchain: IDXGISwapChain1,
    /// Held so the device outlives every resource made from it.
    _device: ID3D11Device,
    /// Held so the compositor keeps the visual alive.
    _composition: IDCompositionDevice,
    _composition_target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    context: ID2D1DeviceContext,
    render_target: ID2D1RenderTarget,
    back_buffer: Option<ID2D1Bitmap1>,
    dwrite: IDWriteFactory,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    /// Layouts and their metrics, grouped by font so a lookup by `&str` does not
    /// allocate a key for every text draw (each shadow offset is one draw).
    layouts: HashMap<(Family, u32), HashMap<String, CachedLayout>>,
    layout_count: usize,
    brushes: HashMap<[u8; 4], Brush>,
    width: u32,
    height: u32,
    /// Device pixels per point for the frame being drawn.
    ppp: f32,
    /// True once the current frame has called `BeginDraw`.
    started: bool,
    warned: bool,
}

/// One DirectWrite layout with the metrics needed to place it.
#[derive(Clone)]
struct CachedLayout {
    layout: IDWriteTextLayout,
    width: f32,
    height: f32,
    baseline: f32,
}

impl Renderer {
    fn new(hwnd: HWND, width: u32, height: u32) -> anyhow::Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let mut device = None;
            let mut level = D3D_FEATURE_LEVEL_11_0;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                    D3D_FEATURE_LEVEL_10_0,
                ]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut level),
                None,
            )
            .context("cannot create the Direct3D 11 device")?;
            let device = device.context("Direct3D 11 returned no device")?;

            let dxgi_device: IDXGIDevice = device.cast().context("no DXGI device")?;
            let adapter = dxgi_device.GetAdapter().context("no DXGI adapter")?;
            let factory: IDXGIFactory2 = adapter.GetParent().context("no DXGI factory")?;

            let description = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swapchain = factory
                .CreateSwapChainForComposition(&device, &description, None)
                .context("cannot create the composition swap chain")?;

            let composition: IDCompositionDevice =
                DCompositionCreateDevice(&dxgi_device).context("no compositor device")?;
            let target = composition
                .CreateTargetForHwnd(hwnd, true)
                .context("no composition target")?;
            let visual = composition
                .CreateVisual()
                .context("no composition visual")?;
            visual.SetContent(&swapchain)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;

            let d2d_device = D2D1CreateDevice(&dxgi_device, None).context("no Direct2D device")?;
            let context = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .context("no Direct2D device context")?;
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            context.SetUnitMode(D2D1_UNIT_MODE_DIPS);

            let render_target: ID2D1RenderTarget =
                context.cast().context("no Direct2D render target")?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .context("no DirectWrite factory")?;

            let mut renderer = Self {
                swapchain,
                _device: device,
                _composition: composition,
                _composition_target: target,
                _visual: visual,
                context,
                render_target,
                back_buffer: None,
                dwrite,
                formats: HashMap::new(),
                layouts: HashMap::new(),
                layout_count: 0,
                brushes: HashMap::new(),
                width,
                height,
                ppp: 1.0,
                started: false,
                warned: false,
            };
            renderer.prepare_target()?;
            Ok(renderer)
        }
    }

    /// Attach the current swap chain image to the drawing context.
    fn prepare_target(&mut self) -> anyhow::Result<()> {
        unsafe {
            let surface: IDXGISurface = self.swapchain.GetBuffer(0)?;
            let properties = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bitmap = self
                .context
                .CreateBitmapFromDxgiSurface(&surface, Some(&properties))
                .context("cannot wrap the swap chain surface")?;
            self.context.SetTarget(&bitmap);
            self.back_buffer = Some(bitmap);
        }
        Ok(())
    }

    fn ensure_size(&mut self, width: u32, height: u32) -> anyhow::Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return Ok(());
        }
        unsafe {
            self.context.SetTarget(None);
            self.back_buffer = None;
            self.brushes.clear();
            self.swapchain.ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.width = width;
        self.height = height;
        self.prepare_target()
    }

    /// Start a frame: remember the point-to-pixel scale and leave the surface
    /// untouched until something is actually drawn.
    fn prepare(&mut self, ppp: f32) {
        self.ppp = ppp.max(0.05);
        self.started = false;
    }

    /// Begin Direct2D drawing lazily, so a hidden HUD costs no clear or present.
    fn ensure_started(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        unsafe {
            self.render_target.BeginDraw();
            self.render_target.Clear(None);
            let scale = Matrix3x2 {
                M11: self.ppp,
                M12: 0.0,
                M21: 0.0,
                M22: self.ppp,
                M31: 0.0,
                M32: 0.0,
            };
            self.render_target.SetTransform(&scale);
        }
    }

    /// Finish the frame. Returns whether anything was drawn and presented.
    fn finish(&mut self) -> anyhow::Result<bool> {
        if !self.started {
            return Ok(false);
        }
        self.started = false;
        unsafe {
            self.render_target.EndDraw(None, None)?;
            self.swapchain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(true)
    }

    /// Present one transparent frame, to remove content that is no longer drawn.
    fn clear_and_present(&mut self) -> anyhow::Result<()> {
        self.ensure_started();
        self.finish()?;
        Ok(())
    }

    fn started(&self) -> bool {
        self.started
    }

    fn report(&mut self, error: anyhow::Error) {
        if !self.warned {
            self.warned = true;
            eprintln!("wtaid: cannot draw the overlay: {error}");
        }
    }

    fn brush(&mut self, colour: Color) -> anyhow::Result<Brush> {
        let key = [colour.r, colour.g, colour.b, colour.a];
        if let Some(brush) = self.brushes.get(&key) {
            return Ok(brush.clone());
        }
        let value = D2D1_COLOR_F {
            r: f32::from(colour.r) / 255.0,
            g: f32::from(colour.g) / 255.0,
            b: f32::from(colour.b) / 255.0,
            a: f32::from(colour.a) / 255.0,
        };
        let brush = unsafe { self.render_target.CreateSolidColorBrush(&value, None)? };
        if self.brushes.len() > 64 {
            self.brushes.clear();
        }
        self.brushes.insert(key, brush.clone());
        Ok(brush)
    }

    fn text_format(&mut self, font: Font) -> anyhow::Result<IDWriteTextFormat> {
        let key = FormatKey {
            family: font.family,
            size: font.size.to_bits(),
        };
        if let Some(format) = self.formats.get(&key) {
            return Ok(format.clone());
        }
        let family = match font.family {
            Family::Proportional => w!("Segoe UI"),
            Family::Monospace => w!("Consolas"),
        };
        let format = unsafe {
            self.dwrite.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size.max(1.0),
                w!(""),
            )?
        };
        unsafe {
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        }
        if self.formats.len() > 64 {
            self.formats.clear();
        }
        self.formats.insert(key, format.clone());
        Ok(format)
    }

    fn layout(&mut self, text: &str, font: Font) -> anyhow::Result<CachedLayout> {
        let key = (font.family, font.size.to_bits());
        if let Some(cached) = self.layouts.get(&key).and_then(|by_text| by_text.get(text)) {
            return Ok(cached.clone());
        }
        let format = self.text_format(font)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            self.dwrite
                .CreateTextLayout(&wide, &format, 10000.0, 10000.0)?
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let mut line = DWRITE_LINE_METRICS::default();
        let mut lines = 0u32;
        unsafe {
            layout.GetMetrics(&mut metrics)?;
            layout.GetLineMetrics(Some(std::slice::from_mut(&mut line)), &mut lines)?;
        }
        let baseline = if lines > 0 {
            line.baseline
        } else {
            metrics.height
        };
        let cached = CachedLayout {
            layout,
            width: metrics.width,
            height: metrics.height,
            baseline,
        };
        if self.layout_count >= 512 {
            self.layouts.clear();
            self.layout_count = 0;
        }
        self.layouts
            .entry(key)
            .or_default()
            .insert(text.to_string(), cached.clone());
        self.layout_count += 1;
        Ok(cached)
    }

    fn draw_styled_text(
        &mut self,
        position: Pos2,
        align: Align,
        text: &str,
        font: Font,
        colour: Color,
        outline: Option<TextOutline>,
    ) -> anyhow::Result<()> {
        let cached = self.layout(text, font)?;
        let x = match align {
            Align::LeftTop | Align::LeftCenter | Align::LeftBaseline => position.x,
            Align::RightBaseline => position.x - cached.width,
        };
        let y = match align {
            Align::LeftTop => position.y,
            Align::LeftCenter => position.y - cached.height / 2.0,
            Align::LeftBaseline | Align::RightBaseline => position.y - cached.baseline,
        };
        // Snap the text origin to whole pixels: the same glyph at a fractional
        // position is rasterised heavier or lighter, so two indicators on
        // different fractional coordinates looked like different fonts.
        let x = (x * self.ppp).round() / self.ppp;
        let y = (y * self.ppp).round() / self.ppp;
        self.ensure_started();
        if let Some(outline) = outline {
            let brush = self.brush(outline.colour)?;
            let width = outline.width;
            for [offset_x, offset_y] in [
                [-width, 0.0],
                [width, 0.0],
                [0.0, -width],
                [0.0, width],
                [-width, -width],
                [width, -width],
                [-width, width],
                [width, width],
            ] {
                unsafe {
                    self.render_target.DrawTextLayout(
                        Vector2 {
                            X: x + offset_x,
                            Y: y + offset_y,
                        },
                        &cached.layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
        }
        let brush = self.brush(colour)?;
        unsafe {
            self.render_target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &cached.layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    fn draw_text(
        &mut self,
        position: Pos2,
        align: Align,
        text: &str,
        font: Font,
        colour: Color,
    ) -> anyhow::Result<()> {
        self.draw_styled_text(position, align, text, font, colour, None)
    }

    fn fill(&mut self, rect: Rect, radius: f32, colour: Color) -> anyhow::Result<()> {
        self.ensure_started();
        let brush = self.brush(colour)?;
        let area = to_rect(rect);
        let radius = radius.max(0.0);
        unsafe {
            if radius > 0.0 {
                self.render_target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: area,
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &brush,
                );
            } else {
                self.render_target.FillRectangle(&area, &brush);
            }
        }
        Ok(())
    }

    fn outline(&mut self, rect: Rect, radius: f32, stroke: Stroke) -> anyhow::Result<()> {
        self.ensure_started();
        let brush = self.brush(stroke.color)?;
        let area = to_rect(rect);
        let radius = radius.max(0.0);
        unsafe {
            if radius > 0.0 {
                self.render_target.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: area,
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &brush,
                    stroke.width,
                    None,
                );
            } else {
                self.render_target
                    .DrawRectangle(&area, &brush, stroke.width, None);
            }
        }
        Ok(())
    }
}

impl Painter for Renderer {
    fn text(&mut self, position: Pos2, align: Align, text: &str, font: Font, colour: Color) {
        if let Err(error) = self.draw_text(position, align, text, font, colour) {
            self.report(error);
        }
    }

    fn shadowed_text(
        &mut self,
        position: Pos2,
        align: Align,
        text: &str,
        font: Font,
        colour: Color,
        outline: TextOutline,
    ) {
        if let Err(error) =
            self.draw_styled_text(position, align, text, font, colour, Some(outline))
        {
            self.report(error);
        }
    }

    fn rect_filled(&mut self, rect: Rect, radius: f32, colour: Color) {
        if colour.a == 0 {
            return;
        }
        if let Err(error) = self.fill(rect, radius, colour) {
            self.report(error);
        }
    }

    fn rect_stroke(&mut self, rect: Rect, radius: f32, stroke: Stroke) {
        if stroke.color.a == 0 || stroke.width <= 0.0 {
            return;
        }
        if let Err(error) = self.outline(rect, radius, stroke) {
            self.report(error);
        }
    }

    fn image(&mut self, image: &Image, rect: Rect) {
        let Some(Bitmap(bitmap)) = &image.0 else {
            return;
        };
        self.ensure_started();
        let area = to_rect(rect);
        unsafe {
            self.render_target.DrawBitmap(
                bitmap,
                Some(&area),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    fn create_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Image {
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 || rgba.len() < expected {
            return Image::none();
        }
        self.ensure_started();
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_R8G8B8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        let size = D2D_SIZE_U { width, height };
        let result = unsafe {
            self.context.CreateBitmap(
                size,
                Some(rgba.as_ptr() as *const c_void),
                width * 4,
                &properties,
            )
        };
        match result {
            Ok(bitmap) => Image(Some(Bitmap(bitmap))),
            Err(error) => {
                self.report(error.into());
                Image::none()
            }
        }
    }
}

fn to_rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    }
}
