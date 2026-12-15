# Profiles

A profile is the whole HUD layout: a canvas, and a list of indicators each with
its own position. It is plain JSON. The settings window edits it, the overlay
watches the file and redraws within half a second.

## File

Profiles live in `config/profiles/<name>.json` next to the executable.
`config/config.json` → `overlay.profile` selects the file stem; the default
is `default`. One profile is active at a time; per-aircraft switching is
optional.

```json
{
  "version": 1,
  "canvas": { "width": 320, "height": 320 },
  "indicators": [
    { "field": "ias_kmh", "x": 16, "y": 16, "width": 160, "size": 20 },
    { "field": "altitude_m", "x": 16, "y": 56, "width": 160, "size": 20 },
    { "field": "endurance_min", "x": 16, "y": 136, "width": 160, "size": 20 }
  ]
}
```

## Resolution and DPI

Profile coordinates and font sizes are in logical points, so Windows display
scaling (125%, 150%, 200%) is handled by the per-monitor DPI-aware overlay and
Direct2D. On a monitor whose logical size differs from the profile canvas — for
example 2K at 100% or 4K at 150%, where a 1920×1080 profile is not yet the same
logical size — a full-screen 16:9 canvas is fitted automatically to the primary
monitor (positions and font sizes scale together; small custom panels and very
different aspect ratios are left unchanged). **По размеру монитора** in the
profile tab scales the layout and stores the new canvas size.

## Keys

| Key | Meaning |
| --- | --- |
| `canvas.width`, `canvas.height` | canvas in points; the overlay window is this size × `overlay.scale` |
| `field` | which number to draw, see the table below |
| `engine` | 1-based engine for engine fields (`rpm`, `power_hp`, …); default 1 |
| `x`, `y` | top-left of the indicator inside the canvas, in points |
| `width` | width of the value column; the unit is drawn after it |
| `size` | font size of the value; the label uses the same size, the unit 85% |
| `label`, `unit`, `decimals` | optional overrides; omitted means the field default |
| `smoothing_ms` | exponential smoothing time constant; `0`/absent is raw |
| `expression` | formula that replaces the field's value |
| `show_if` | formula that must be true for the indicator to be drawn |
| `show_if_condition` | optional threshold mode for visibility: `above` or `below` |
| `show_if_value` | threshold for `show_if_condition`, in the indicator's unit |

The label is drawn at `x`, the value right-aligned at `x + width`, and the unit
at `x + width + 6`. Every indicator is independent: moving one does not move the
others.

## Formulas

`expression` replaces the field's value with a formula over the same variables.
The field stays in the profile as a fallback for label, unit and precision
defaults, but is not drawn while an expression is present.

```json
{
  "field": "ias_kmh",
  "expression": "(tas_kmh - ias_kmh) / 3.6",
  "label": "ΔV",
  "unit": "m/s",
  "decimals": 1,
  "x": 20, "y": 120, "width": 160, "size": 20
}
```

Variables are the names from the fields table. `pi` is also available.
Operators: `+ - * / %`, comparisons `> >= < <= == !=`, logic `&& || !`, and
parentheses. Functions: `min(a, b)`, `max(a, b)`, `abs(x)`, `clamp(x, low,
high)`, `sqrt(x)`, `round(x)`, `floor(x)`, `ceil(x)`. Comparisons are strict;
`==`/`!=` use a small tolerance.

If a variable is missing, a division by zero happens, or the result is not
finite, the indicator draws `—`. A formula that produces a boolean cannot be
used as a value; a bare number cannot be used as a condition. Invalid syntax is
reported by the settings window; the overlay logs it and hides that indicator.

`show_if` is a formula condition. A simpler mode is `show_if_condition` +
`show_if_value`: it compares the indicator's displayed value (after smoothing)
with the threshold, so no formula is needed. The two modes are exclusive; a threshold clears
`show_if`. When the condition is false (or missing), the indicator is not
drawn. On the settings preview it is still shown, because the editor needs it.

## Smoothing

`smoothing_ms` applies a time-based exponential moving average to the value that
is drawn (and therefore to colour rules). It is independent of the frame rate:
the weight of a new sample depends on the time since the previous one, so 20 Hz
and 60 Hz behave the same. `0` or absent draws the raw value.

A good start for jittery fields is 300–600 ms:

```json
{ "field": "load_factor", "x": 200, "y": 16, "width": 100, "size": 24, "smoothing_ms": 400 }
```

Use it for `load_factor`, `vertical_speed_mps` and `aoa_deg`; fuel and endurance
can take more. Larger values are smoother but lag more. The filter restarts after
a two-second gap, a hangar frame or an aircraft change, and the first sample
after a restart passes through unchanged.

## Colour and thresholds

`color` sets the value colour (`#rrggbb`). `rules` override it when a threshold
or a condition matches; the first matching rule wins. A rule is either the
legacy `condition`/`value` pair, or a `when` formula that can use several fields:

```json
{ "when": "load_factor > 8 && gear_percent > 0", "color": "#ff5555" }
```

Legacy comparisons are strict. `when` conditions are evaluated on the raw
telemetry fields; the legacy threshold sees the smoothed displayed value.

```json
{
  "field": "load_factor",
  "x": 200, "y": 16, "width": 100, "size": 24,
  "color": "#f5f5f5",
  "rules": [
    { "condition": "above", "value": 8.0, "color": "#ff5555" },
    { "condition": "above", "value": 4.0, "color": "#ffaa33" }
  ]
}
```

A useful starting set:

| Field | Rule |
| --- | --- |
| `load_factor` | `above 8` red, `above 4` orange |
| `endurance_min` | `below 5` orange, `below 2` red |
| `gear_percent` | `above 0.5` green or yellow | 
| `flaps_percent` | `above 0.5` yellow |
| `oil_temperature_c` | `above 100` red |

Only the value is tinted; the label and unit stay grey. Invalid colours are
ignored and dropped when the profile is loaded. Up to 16 rules per indicator;
the settings window edits them with colour pickers.

## Fields

Every value the HUD can draw is a *field*. Engine fields accept `engine` from
1 to 8; a formula reaches another engine with a suffix (`rpm_2`,
`oil_temperature_c_3`). Without a suffix, formulas use engine 1.

| Name | Label | Unit | Decimals | Notes |
| --- | --- | --- | --- | --- |
| `ias_kmh` | IAS | km/h | 0 | |
| `ias_mps` | IAS | m/s | 1 | |
| `tas_kmh` | TAS | km/h | 0 | |
| `tas_mps` | TAS | m/s | 1 | |
| `mach` | MACH | | 2 | |
| `altitude_m` | ALT | m | 0 | |
| `altitude_ft` | ALT | ft | 0 | |
| `radar_altitude_m` | RALT | m | 0 | only when the game reports radar altitude |
| `vertical_speed_mps` | VY | m/s | 1 | |
| `load_factor` | G | g | 2 | former label `NY` |
| `aoa_deg` | AOA | ° | 1 | |
| `aos_deg` | AOS | ° | 1 | angle of sideslip |
| `heading_deg` | HDG | ° | 0 | |
| `pitch_deg` | PITCH | ° | 1 | positive nose down |
| `roll_angle_deg` | ROLL | ° | 0 | |
| `roll_rate_deg_s` | ROLL RATE | °/s | 1 | |
| `roll_time_s` | ROLL T | s | 1 | time for 360° at the current rate |
| `turn_rate_deg_s` | TURN RATE | °/s | 1 | from load factor and TAS |
| `turn_time_s` | TURN T | s | 1 | time for 360° |
| `turn_radius_m` | RADIUS | m | 0 | |
| `acceleration_mps2` | ACCEL | m/s² | 1 | derivative of TAS |
| `specific_energy_jkg` | ENERGY | J/kg | 0 | `g·H + V²/2` |
| `sep_mps` | SEP | m/s | 1 | derivative of specific energy |
| `horizontal_speed_kmh` | HSPD | km/h | 0 | `sqrt(TAS² − Vy²)` |
| `glide_range_m` | GLIDE | m | 0 | distance to the ground at the current glide ratio |
| `fuel_kg` | FUEL | kg | 0 | |
| `fuel_percent` | FUEL MAX | % | 0 | fuel as a share of the full tanks |
| `fuel_flow_kg_min` | FLOW | kg/min | 1 | |
| `endurance_min` | ENDUR | | 0 | drawn as `m:ss`; conditions see minutes |
| `bsfc` | BSFC | g/hp/h | 0 | fuel flow per power |
| `tsfc` | TSFC | kg/kgf/h | 2 | fuel flow per thrust |
| `flaps_percent` | FLAPS | % | 0 | |
| `gear_percent` | GEAR | % | 0 | |
| `airbrake_percent` | BRAKE | % | 0 | |
| `aileron_percent` | AIL | % | 0 | |
| `elevator_percent` | ELEV | % | 0 | |
| `rudder_percent` | RUD | % | 0 | |
| `mixture_percent` | MIX | % | 0 | engine field |
| `radiator_percent` | RAD | % | 0 | |
| `oil_radiator_percent` | OIL RAD | % | 0 | |
| `wing_sweep_percent` | SWEEP | % | 0 | |
| `wing_sweep_lever_percent` | SWEEP LVR | % | 0 | |
| `nozzle_deg` | NOZZLE | ° | 0 | VTOL |
| `throttle_percent` | THR | % | 0 | engine field, 110 = afterburner |
| `rpm` | RPM | | 0 | engine field |
| `manifold_pressure_atm` | MANIFOLD | atm | 2 | engine field |
| `supercharger_gear` | S/C | | 0 | engine field |
| `power_hp` | POWER | hp | 0 | engine field |
| `thrust_kgf` | THRUST | kgf | 0 | engine field |
| `propeller_efficiency_percent` | PROP EFF | % | 0 | engine field |
| `propeller_pitch_deg` | PROP PITCH | ° | 1 | engine field |
| `oil_temperature_c` | OIL | °C | 1 | engine field |
| `water_temperature_c` | WATER | °C | 1 | engine field; old name `coolant_temperature_c` |
| `head_temperature_c` | HEAD | °C | 1 | engine field |
| `wep_time_s` | WEP | | 0 | drawn as `m:ss`; conditions see seconds |

`acceleration_mps2`, `sep_mps` and `wep_time_s` need a previous frame, so they
show `—`/`0:00` on the first frame after entering an aircraft and reset in the
hangar. The other derived fields (`turn_*`, `roll_time_s`, `specific_energy_jkg`,
`horizontal_speed_kmh`, `glide_range_m`, `fuel_percent`, `bsfc`, `tsfc`) are
computed from the current frame.

### Unit variants

Other units such as mph, knots, lbf, °F and ft/min are written as formulas,
not separate fields:

```text
ias_kmh * 0.539957          IAS, knots
tas_kmh * 0.621371          TAS, mph
thrust_kgf * 2.204623       thrust, lbf
fuel_kg * 2.204623          fuel, lb
vertical_speed_mps * 196.85 climb, ft/min
oil_temperature_c * 1.8 + 32  oil, °F
```

### Engine fields

Set `engine` on the indicator:

```json
{ "field": "rpm", "engine": 2, "x": 16, "y": 16, "width": 100, "size": 20 }
```

The label becomes `RPM 2` automatically unless `label` is set. In formulas use
`rpm_2`, `thrust_kgf_3`, `oil_temperature_c_4` and so on. The settings window
shows a «Двигатель» field next to «Поле» for engine fields.

## Sound alerts

The profile can carry an `alerts` array. An alert condition is either a formula
or a threshold over an indicator on the canvas (`indicator` + `condition` +
`value`). Each alert plays a built-in tone or a WAV/OGG file, on the rising
edge, on a timer or looped while the condition stays true. See
[`alerts.md`](alerts.md) for the schema and trigger rules.

## Several profiles

Every `*.json` file in the profiles directory is a profile. The settings window
lists them and provides create, duplicate, rename and delete. A new profile gets
a monitor-sized canvas and the default seven indicators; a duplicate copies the
current layout. The active name lives in `config/config.json` → `overlay.profile`, and
the overlay switches to it within half a second without a restart.

The last profile cannot be deleted; deleting the active one switches to the
first remaining. Names are reduced to ASCII letters, digits, `-` and `_`; a
collision gets `-2`, `-3` and so on.

## Aircraft binding (optional)

Profiles can switch automatically when the player enters an aircraft. The
feature is off by default:

```json
"aircraft": {
  "enabled": true,
  "default_profile": "main",
  "profiles": {
    "f_16a_block_15_adf": "f16",
    "a6m2": "zero"
  }
}
```

Keys are the `type` field from `/indicators` (not the display name).
`default_profile` is used when the aircraft has no mapping; an empty string
means «не менять» and keeps the current profile. The overlay switches on
entering an aircraft, persists the choice to `config/config.json` so the settings
window follows, and does nothing in the hangar.
A manual profile switch during the same aircraft is not overridden; editing the
mapping or re-entering the aircraft applies it again. If the mapped profile file
is missing, the overlay logs a warning and keeps the current profile.

**Взять текущий** in the settings window polls the game once and fills the
aircraft type, so it does not have to be typed or looked up by hand.

## Editing

Settings → **Профили**:

- drag a block on the preview to move it; with several selected they move
  together;
- **Ctrl+click** adds or removes a block from the selection;
- `Alt+Shift+arrows` in the overlay move the selected indicators, or every
  indicator when nothing is selected;
- click a block or a list row, then edit field, label, unit, decimals, font size,
  width and x/y;
- **Добавить индикатор** adds a new block, **Удалить выбранные** removes the selection;
- set the canvas size, or press **По размеру монитора** (Windows) to fill the
  primary monitor;
- edits are saved 300 ms after the last change, and the overlay reloads the
  profile within half a second.

The HUD window is moved by dragging it with click-through off; `Alt+Shift+R`
puts it back to 24,24, and the clamp keeps it inside a monitor. Indicator
positions are relative to that window.

A new profile starts with a canvas the size of the primary monitor (the button
**По размеру монитора** does the same and resets the window to the monitor
origin), so indicator coordinates line up with screen coordinates. If the game
runs on a secondary monitor, set the canvas manually or move the window.

The selection is written to `config/selection.json`; the overlay reads it so
its arrow hotkeys know what to move.

## Text indicators

A text item reads a number from the screen with the local neural model and draws
it like an indicator. It lives in the profile next to `indicators`:

```json
"texts": [
  {
    "name": "flare",
    "anchor": "flare",
    "search": [40, 180, 320, 120],
    "scale": 2,
    "x": 24, "y": 120, "size": 20,
    "prefix": "ЛТЦ ", "suffix": "",
    "visible": true
  }
]
```

- `anchor` — a calibrated label from the glyphs directory; the overlay finds it
  inside `search` (window pixels) and reads the digits to its right;
- `reference_width`, `reference_height` — game-window resolution when `search`
  and the anchor were calibrated (the picker writes these). On 2K/4K the search
  band, anchor template and value offsets scale with the window height, and
  the OCR upscale factor is adjusted automatically; older profiles without
  these fields default to 1920×1080;
- `scale` — upscale before OCR; about 2 for 14-pixel HUD glyphs;
- `x`, `y`, `size` — where and how the text is drawn on the canvas; it uses the
  same value colour as indicators;
- the value is tracked: a weak read, a jump or a lost digit holds the previous
  number;
- leaving the aircraft (back to the hangar) clears the values and pauses the
  reader, so the next sortie starts from an empty HUD instead of the previous
  loadout's numbers.

The settings window edits texts in the profile tab, section «Текстовые
индикаторы». The easiest way to fill `anchor` and `search` is the **«Выбрать в
игре»** button: the overlay freezes one frame of the game window, you drag a box
around the digits and then around their label, and it calibrates the anchor and
writes both fields. `search` is the bounding box of the two rectangles with some
slack for rows that shift.

They need the full overlay build (`text` feature) and a `models` folder with the
recognition model next to it; the lite build has no screen text.

## Limits

- one active profile at a time; per-aircraft switching is optional;
- no thresholds or colour rules yet, only labels, units, positions and sizes;
- hand-edited values are clamped: canvas 100–8192 points, font 8–96, width
  20–1000, positions inside the canvas, at most 64 indicators.
