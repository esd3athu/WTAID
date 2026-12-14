# Overlay

The HUD is a separate process from the settings window. It renders the active
[indicator profile](profiles.md) and owns its window; settings live in
`config/config.json`, which the settings window edits and the overlay watches. The
settings window stops the overlay it launched when it closes; an overlay run by
hand is independent. See [`gui.md`](gui.md).

## Window

- borderless, transparent and always on top; only the text is drawn, with a dark
  outline. `overlay.backdrop` in the config draws a dark panel behind it;
- drawn with Direct2D into a Direct3D 11 swap chain that DirectComposition puts
  on screen with premultiplied alpha. Transparency is per pixel, so there is no
  colour key, no layered-window blend and no DWM blur behind. The drawing
  context is scaled by the monitor DPI and text is laid out by DirectWrite
  (Segoe UI for labels, Consolas for numbers, so digits do not jump);
- the window is the profile canvas × `overlay.scale`; every indicator has its own
  `x`, `y`, font size and value width inside that canvas;
- click-through unless `overlay.click_through` is off; with it off the whole
  panel is a drag handle;
- does not activate itself on start, because War Thunder pauses when it loses
  focus and a paused game freezes the telemetry;
- hidden from the taskbar; close it with the exit hotkey, the settings window,
  or `Escape` when it has focus;
- the position is saved to `config/window.json` after a move and restored next
  time;
  the settings window can reset it;
- stays inside a monitor: hotkey steps, the end of a drag, a restored position
  and a position written by the settings window are clamped to the monitor with
  the largest overlap, or to the nearest monitor if the window is entirely
  off-screen. Monitor enumeration is Windows-only for now; elsewhere the clamp
  is a no-op;
- `Alt+Shift+arrows` move the **selected indicators** (all of them when nothing
  is selected) while the overlay stays unfocused, including while War Thunder
  has focus. `Alt+Shift+H` hides/shows it, `R` resets the window position, `Q`
  quits. The chord can be switched to `Ctrl+Alt` in the settings for users whose
  layout switch takes `Alt+Shift`;
- `hide_in_hangar` hides the HUD while the player is not in an aircraft.
  `/state` `valid` is authoritative when the frame has it; some builds keep
  `/indicators` `valid` true in the hangar, so a frame with fully extended
  landing gear and zero fuel is treated as parked as well. Airspeed is not
  used, because in the hangar it can jitter between 0 and 1 m/s. A parked
  aircraft with fuel still shows the HUD.

Hotkeys are registered one by one: if a chord is already owned by another
program, the overlay prints a warning and keeps the others.

## Running

Normally run the settings window and press **Запустить**:

```console
$ wtaid
```

The GUI passes `--config`, and the overlay keeps running when the settings
window is closed.

By hand:

```console
$ wtaid-overlay                      # config.json, live game
$ wtaid-overlay sortie2.jsonl        # replay a recording
$ wtaid-overlay sortie2.jsonl --speed 0.5
$ wtaid-overlay --url http://172.20.224.1:8111   # from WSL
$ wtaid-overlay --interactive        # clickable window, for setup
$ wtaid-overlay --config other.json
```

Only one overlay runs at a time. It writes `overlay.heartbeat` every two seconds and
refuses to start while another heartbeat is fresh; `--force` bypasses the check.

Telemetry is polled at `telemetry.poll_hz` (20 by default) on its own thread. The
window repaints at 50 Hz and only reads the latest frame, so a slow or stopped
game never blocks rendering. Indicator movement uses the same frames, so holding
an arrow moves the selection by `hotkeys.move_step` points per frame.

## Configuration

The configuration lives in `config/config.json` next to the executable. Missing
fields fall back to defaults; out-of-range values are clamped. The GUI is the
normal editor, but hand-editing works and is picked up within half a second.

The same `config` folder holds `window.json` (overlay-owned, last position),
`selection.json` (selected indicators) and the user's profiles, glyphs and
sounds. `overlay.heartbeat` stays next to the executable because it belongs to
a running process. None of these files is meant to be edited by hand.

## Indicators

The active profile (selected in the settings window, stored in
`config/config.json` → `overlay.profile`) decides what is drawn, where and in which
colour; switching profiles while the overlay runs applies within half a second.
If the optional aircraft binding is enabled, entering a mapped aircraft switches
to its profile automatically. See
[`profiles.md`](profiles.md) for the schema, thresholds and the full field list.
The default profile contains `IAS`, `ALT`, `FUEL`, `ENDUR`, `FLAPS`, `GEAR` and
`BRAKE` in one column. Adding `TAS`, `MACH`, `NY`, `AOA`, throttle, RPM or thrust is a
matter of adding a `field` to the profile.

`ENDUR` is drawn as `4:46` (or `1:05:12` past an hour). It uses a positive
`fuel_consume` when the game provides one and differentiates the fuel gauge
otherwise; see
[`telemetry.md`](telemetry.md#fuel-flow-when-the-game-reports-zero).

Per-indicator `smoothing_ms` averages jittery values before they are drawn and
before colour rules are applied; 0 leaves the raw frame. `expression` replaces
the field with a formula, `rules[].when` allows multi-field colours, and
`show_if` hides an indicator until its condition is true. An invalid formula is
logged once and the indicator draws `—`.

Profiles can also define sound alerts (`alerts`). A condition is a formula or a
threshold over an indicator on the canvas; the alert is edge-triggered, can
repeat while it stays true, or can loop continuously. See
[`alerts.md`](alerts.md).

A field the game did not send renders as `—`; the other lines stay. Before the
first frame the window says it is waiting. If the connection drops later, the
last frame stays on screen with a warning line rather than going blank.

## What is not there yet

- one active profile, no automatic per-aircraft switching;
- no hotkey to toggle click-through or change the scale; the config file still
  carries `overlay.click_through`, `overlay.scale` and `overlay.backdrop`, but
  they are no longer edited from the settings window;
- no smoothing, the numbers are raw frames;
- monitor enumeration on macOS and Linux (the clamp is Windows-only for now).

The next milestone adds multiple profiles with per-aircraft switching and an
expression language on top of the profile format.

## MSI Afterburner / RTSS

RivaTuner Statistics Server injects into every process that presents a
Direct3D or OpenGL swapchain, and the overlay presents a transparent Direct3D 11
swapchain. RTSS would draw its OSD into the game and into the overlay window, so
the same stats appear twice.

`wtaid-overlay.exe` exports the `RTSSHooksCompatibility` symbol, which tells
RTSS to skip the process. If the duplicate comes back, check that the RTSS
profile for `wtaid-overlay.exe` (or the global profile) does not set
`ForceHooking=1`. Setting **Application detection level** to **None** for
`wtaid-overlay.exe` also works and needs no rebuild.

## Game window

The overlay is always-on-top and click-through, so it would otherwise float over
the desktop whenever the game is not the active window. Twice a second it asks
`wtaid-game` where the game is: that crate enumerates every top-level window,
matches the process image (`aces.exe`, `warthunder`) and reports whether the
window is minimized and whether it is the foreground window.

The overlay is hidden while the game is minimized **or** another application is
in front: alt-tab, the Start menu, a browser. Borderless War Thunder is not
minimized by alt-tab, so checking `IsIconic` alone would miss it.

Hiding means the HUD stops drawing. The window itself stays transparent and
click-through, so the frame loop keeps running and the same check can show the
HUD again. Hiding the OS window instead would stop the loop and leave no way to
bring it back.

It does not hide while the overlay itself is interactive (click-through off),
because setting the HUD up takes the focus away from the game. The option
«Скрывать, когда игра не в фокусе» turns the whole check off.

To see what the overlay sees, run:

```powershell
.\wtaid_full\wtaid-tools.exe window
```

It prints every window with its process, area and state, and says what the
overlay would do right now.

