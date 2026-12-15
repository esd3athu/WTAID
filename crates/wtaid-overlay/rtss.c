/*
 * Opt WTAID out of RivaTuner Statistics Server hooking.
 *
 * RTSS (the on-screen display behind MSI Afterburner) injects into processes
 * that present a Direct3D or OpenGL swapchain. The overlay presents a
 * transparent DirectComposition window, so without this export RTSS draws its
 * OSD into that window as well and the same stats appear twice over the game.
 *
 * RTSS skips a process whose executable exports `RTSSHooksCompatibility`. The
 * user can still force the hook back with `ForceHooking=1` in the RTSS profile.
 *
 * This lives in C so the marker is a plain exported data symbol, independent
 * of Rust name mangling.
 */
__declspec(dllexport) unsigned long RTSSHooksCompatibility = 0;
