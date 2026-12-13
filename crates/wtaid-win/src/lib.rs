//! Small Windows helpers that have no safe wrapper in the standard crates.
//!
//! This crate deliberately does not inherit the workspace `unsafe_code`
//! policy: the Win32 calls below are the only unsafe code in WTAID, and they
//! are kept here so the rest of the workspace stays free of it.

/// Opt a layered window into per-pixel alpha composition by DWM.
///
/// `with_transparent(true)` alone is not enough on Windows for an OpenGL
/// surface: the window becomes layered, but DWM ignores its alpha channel.
/// An empty blur region (a rectangle just outside the client area) tells DWM
/// to honour the premultiplied alpha instead.
///
/// Returns `false` when DWM composition is unavailable or the call fails.
#[cfg(windows)]
pub fn enable_dwm_transparency(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DwmEnableBlurBehindWindow, DwmIsCompositionEnabled, DWM_BLURBEHIND, DWM_BB_BLURREGION,
        DWM_BB_ENABLE,
    };
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE,
        LWA_ALPHA, WS_EX_LAYERED,
    };

    // SAFETY: `hwnd` is a live window handle supplied by the caller. The
    // region is created and destroyed inside this call; DWM copies it.
    unsafe {
        let hwnd = hwnd as HWND;
        let mut composition = 0;
        if DwmIsCompositionEnabled(&mut composition) != 0 && composition == 0 {
            return false;
        }

        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);

        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: 1,
            // (0, 0, -1, -1) is an empty region just outside the client
            // area: nothing is blurred, but DWM starts honouring alpha.
            hRgnBlur: CreateRectRgn(0, 0, -1, -1),
            fTransitionOnMaximized: 0,
        };
        let result = DwmEnableBlurBehindWindow(hwnd, &blur) != 0;
        // Global alpha 255 keeps the layered window visible; the actual
        // transparency comes from the per-pixel alpha.
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        DeleteObject(blur.hRgnBlur as _);
        result
    }
}

/// Not on Windows: there is nothing to do.
#[cfg(not(windows))]
#[must_use]
pub fn enable_dwm_transparency(_hwnd: isize) -> bool {
    false
}
