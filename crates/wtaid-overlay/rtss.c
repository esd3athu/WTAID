/*
 * Opt WTAID out of RivaTuner Statistics Server hooking.
 *
 * RTSS (the on-screen display behind MSI Afterburner) injects into processes
 * that present a Direct3D or OpenGL swapchain. The overlay presents a
 * transparent wgpu window, so without this export RTSS draws its OSD into that
 * window as well and the same stats appear twice over the game.
 *
 * RTSS skips a process whose executable exports `RTSSHooksCompatibility`. The
 * user can still force the hook back with `ForceHooking=1` in the RTSS profile.
 *
 * This lives in C because the workspace forbids `unsafe` Rust, and a stable
 * unmangled export needs `#[unsafe(no_mangle)]`.
 */
__declspec(dllexport) unsigned long RTSSHooksCompatibility = 0;
