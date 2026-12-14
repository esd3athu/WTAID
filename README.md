# WTAID

**English** | [Русский](README_RU.md)

An open-source HUD overlay for War Thunder.

> Status: early public version, actively developed. The primary platform is
> Windows; macOS and Linux are planned.

## Features

- Telemetry indicators from the game's local HTTP API.
- Profiles with formulas, units, sizes, colours, thresholds and visibility
  conditions; per-aircraft profile switching.
- Sound alerts: built-in tones or WAV/OGG, with repeat and loop.
- Text indicators (flares, chaff and other HUD numbers) with a local neural
  model in the full build.
- Read-only: no memory reading, injection, hooks or packet capture. Game
  pixels and OCR models stay on the computer.
- Portable: settings, profiles, glyphs and sounds live in a single `config/`
  folder next to the executable; OCR models stay in `models/`.

## Download

Each release contains two variants:

- **WTAID Lite** (`wtaid_lite`) — the settings window and the overlay. No OCR
  or command line tools, smaller size.
- **WTAID** (`wtaid_full`) — the same plus `wtaid-tools.exe` and OCR models,
  so text indicators work immediately.

Download the archive, extract it anywhere and run `WTAID.exe`. This is a
portable application, so there is no installer. The overlay starts from the
settings window. Windows SmartScreen may warn about an unsigned executable.

## Quick start

1. Start War Thunder and select **Fullscreen window** in the graphics settings.
2. Run `WTAID.exe`.
3. Press **Start**. The HUD appears over the game.
4. The **Profiles** tab edits the indicator layout. The **Sounds** tab
   configures sound alerts. The **Settings** tab holds the telemetry address,
   HUD refresh rate and language.
5. The **Overlay** tab starts and stops the HUD and controls its visibility,
   mouse click-through, hiding outside the aircraft, the window position and
   the global hotkeys.

Hotkeys (configurable, can be disabled):

- `Alt+Shift` or `Ctrl+Alt` + arrows — move the selected indicators;
- + `H` — hide/show the HUD;
- + `R` — reset the overlay position;
- + `Q` — exit.

## Text recognition (Full version)

The full build reads HUD numbers with a local neural model:

- models live in `models/` and are read locally;
- nothing is sent to the internet;
- the settings window has **Pick in game**: the digits and the label anchor are
  selected directly on a frozen game frame;
- `wtaid-tools.exe` provides OCR and glyph calibration.

## Settings

All user data lives in the `config/` folder next to the executable, so it can be
copied between versions in one go:

- `config/config.json` — overlay, telemetry, hotkeys, language;
- `config/profiles/` — indicator profiles;
- `config/glyphs/` — calibrated HUD glyphs and anchors;
- `config/sounds/` — sound alert files;
- `config/selection.json` — which indicators the arrow hotkeys move;
- `config/window.json` — the overlay's last position.

## Safety

WTAID reads only:

- the game's local API at `http://127.0.0.1:8111`;
- the game window through read-only capture for OCR.

There is no memory reading, DLL injection, hooking or network interception.
The full release includes generic OCR models.

## Stack and files

- Rust (edition 2024) for both processes;
- egui/eframe with the glow renderer for the settings window;
- Direct2D and DirectComposition over a Direct3D 11 swap chain for the overlay;
- local HTTP telemetry from `http://127.0.0.1:8111`;
- `ureq` for HTTP, `rodio` for audio, `ocrs`/`rten` for local OCR;
- Windows Graphics Capture for read-only window frames.

```
wtaid_lite/  (or wtaid_full/)
├── WTAID.exe
├── wtaid-overlay.exe
├── models/                 ← read-only OCR models
└── config/
    ├── config.json
    ├── selection.json
    ├── window.json
    ├── profiles/
    ├── glyphs/
    └── sounds/
```

## License

WTAID code is MIT. OCR models are CC BY-SA 4.0; bundled fonts and
dependencies keep their own licenses. See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
