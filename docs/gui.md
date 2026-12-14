# Settings window

`WTAID` (the settings window) is a normal window that edits the config, starts and stops the HUD,
and owns profiles. It is a separate process from the overlay: the overlay is
started from here and is stopped when this window closes. A GUI crash cannot
corrupt the HUD, and the overlay can still be run by hand, in which case it is
independent.

There is no IPC. The GUI writes `config/config.json`, the overlay watches it, and both
sides see each other through `overlay.heartbeat`. That keeps the overlay small
and the contract inspectable with a text editor.

## Tabs

### Оверлей

- status line and **Запустить / Остановить / Перезапустить**;
- **Показывать HUD**, **Мышь проходит сквозь оверлей**, **Скрывать вне
  самолёта**;
- **Сбросить позицию** writes `config/window.json` and the overlay moves back
  to 24,24;
- hotkey chord (`Alt+Shift` or `Ctrl+Alt`), enable switch and the move step.
  Clearing **Включить горячие клавиши / Enable hotkeys** unregisters the global
  hotkeys entirely, so the game keeps every key; the picker's `Esc` still
  works because it is not a global hotkey.

The overlay applies changes within half a second; no restart is needed for
appearance or hotkeys. If the overlay was started outside the GUI, the status
shows it but the stop button is disabled — use the exit hotkey.

### Профили

- profile selector with **Создать**, **Дублировать текущий**, **Переименовать**
  and **Удалить профиль**; switching applies immediately and the overlay follows;
- optional **Профили по самолётам**: enable the switch, choose a **Стандартный
  профиль** for aircraft without a mapping (or «не менять»), add `type →
  profile` rows, and **Взять текущий** polls the game itself and fills the type,
  so no separate connection test is needed. Deleting a profile removes mappings
  to it; renaming repoints them;
- canvas size (or **По размеру монитора** on Windows);
- a preview where each indicator is a block that can be dragged to its own
  position; selected blocks move together;
- **Ctrl+click** selects several indicators, and the editor then applies font
  size, value width and precision to the whole selection;
- add and remove indicators, and a list for selecting overlapping ones;
- the overlay's arrow hotkeys move the selection, or everything when nothing is
  selected;
- field, label, unit, decimals, font size, value width and x/y for the selected
  indicator;
- for engine fields, a **Двигатель** selector (1–8): the label gets the number
  appended (`RPM 2`), and formulas reach another engine with a suffix
  (`rpm_2`);
- a **формула** switch: the multiline expression field sits directly under
  «Источник», with validation, a sample result and a collapsible list of
  variables to insert;
- the **Поле** list expands to a wider popup so long field names are readable;
- **Показывать по условию** can be a formula or, with the formula switch off, a
  simple above/below threshold on the indicator's own value;
- value colour and rules for one indicator: a threshold (higher/lower) or a
  **формула** condition, with native colour pickers;
- smoothing in milliseconds (`0` is raw) for one indicator, or as a shared value
  when several are selected;
- the text-indicator editor explains **Масштаб OCR** in a tooltip: how much the
  crop is enlarged before recognition;
- edits are saved to `profiles/<name>.json` and picked up by the overlay within
  half a second.

See [`profiles.md`](profiles.md) for the file format.

### Звуки

- one card per alert: enable/disable, **Проверить**, delete;
- the condition is either a **formula** with syntax check or a **threshold**:
  pick an indicator from the canvas, choose «выше/ниже» and enter a number.
  Threshold alerts evaluate the indicator's displayed value (including its
  smoothing and formula), like colour thresholds;
- built-in tone with labelled **частота** and **длительность**, or a WAV/OGG
  file with a relative/absolute path and a “file not found” warning;
- volume 0–100 %; the signal is attenuated, so 40–50 % is a comfortable
  level and the top of the slider is a reserve for quiet systems;
- **Частота повтора** (`0` is rising edge only) and **зациклить** for a
  continuous sound while the condition stays true;
- the tab edits the active profile, so alerts travel with profiles;
- the `sounds` folder is created next to `wtaid.exe` on first launch;
- the window reports whether an audio output device is available.

Deleting an indicator converts alerts that referenced it into formulas over
the same value, so they keep working.

### Настройки

- **Язык / Language** — Russian or English for the settings window, applied
  immediately and stored in `config/config.json` as `language`. A new configuration
  starts in English; the old Russian default only applies to configs that
  already store `"language": "russian"`;
- game URL and poll rate. The overlay builds its poller at startup, so these
  apply after **Перезапустить**;
- **Обновление HUD, Гц** — the overlay's redraw rate, applied immediately;
- **Проверить связь** polls the game once and reports the aircraft, IAS,
  altitude and fuel. It runs on a background thread, so a closed game cannot
  freeze the window.

## Files

All in `config/` next to the executable (`wtaid.exe`), so copying that one
folder keeps them:

| File | Owner | Purpose |
| --- | --- | --- |
| `config/config.json` | GUI (overlay watches) | user settings |
| `config/profiles/<name>.json` | GUI (overlay watches) | indicator layout |
| `config/selection.json` | GUI (overlay watches) | selected indicator indices for the hotkeys |
| `config/window.json` | overlay (GUI writes to reset) | last window position |
| `overlay.heartbeat` | overlay | PID and liveness, next to the executable |

Splitting ownership means the GUI never overwrites a position it does not care
about, and the overlay never overwrites a slider the user is dragging.

## Text indicators

The profile tab has a «Текстовые индикаторы» section next to the indicator
editor. Text items are drawn on the canvas as teal boxes and can be dragged with
the mouse; the position is written to the profile. Text uses the same colour as
indicator values, so the HUD looks uniform.

**Выбрать в игре** does the pixel work for you. The full overlay has to be
running. It saves the profile, writes `pick.json` and the overlay picks it up: the overlay moves over the game window,
draws one frozen frame and asks for two rectangles — first the digits, then the
label next to them (`ЛТЦ БКО`). The label becomes the anchor, the search band is
the box around both with slack for shifting rows, and the position is written to
the profile. Left mouse drags a box, right-click undoes the last box, Esc
cancels. The frozen frame means a paused game is fine; War Thunder has to be
running and not minimized.

War Thunder keeps the cursor captured while the aircraft is flying: mouse aim
snaps it back to the centre, and dragging the boxes becomes impractical. Either
pick while the cursor is free, or calibrate from a screenshot without the
picker:

```powershell
wtaid-tools glyphs anchor calibrate --image shot.png --label-region 74,219,82,26 --value-region 227,219,32,26 --name flares
```

Then put the anchor name and the search band (the two boxes plus slack) into
the item in `profiles/<name>.json`.

**Проверить чтение** runs `wtaid-tools neural` with the item's anchor, search
area and scale and shows the digits the model read (or the error). Use it after
picking to confirm that the digits are readable in the current lighting.

Both buttons need the full build: `wtaid-tools.exe` next to `wtaid.exe` for the
reading check, and the `text` overlay for picking. Items are ignored by the lite
overlay.

## Start, save, exit

- **Запустить** spawns `wtaid-overlay` from the same directory with
  `--config <path>`; closing this window stops that child and removes its
  heartbeat.
- **Остановить** kills the child and removes its heartbeat, so a restart is not
  blocked by the three-second freshness window.
- Edits are written 300 ms after the last change and again on exit.
- External changes — for example the overlay's hide/show hotkey — are reloaded
  when the user is not dragging a control or typing in a field.

## Hotkeys

`Alt+Shift+arrows` move the selected indicators (or every indicator when nothing
is selected); `H` hides/shows; `R` resets the HUD window position; `Q` quits. With `Ctrl+Alt` selected the letters and arrows use that chord
instead. If a chord is already registered by another program, the overlay logs
a warning and registers the rest.

On Windows `Alt+Shift` is also the default keyboard-layout switch, which may
make the layout change on release; that is why `Ctrl+Alt` is offered.

## Not there yet

- per-aircraft profiles and automatic profile switching;
- threshold and colour editing;
- a tray icon and a "start with Windows" option;
- a live telemetry preview inside the settings window (the canvas uses sample
  values).

## Starting without a console

``./build.ps1` builds two folders in the project root:

- `wtaid_lite\` — `wtaid.exe` and `wtaid-overlay.exe`. The settings window
  starts the overlay from its own directory, and the build has no console and no
  text recognition, so the folder can be sent as is;
- `wtaid_full\` — the same, plus `wtaid-tools.exe` with the command line tools
  (probe, capture, replay, stats, ocr, glyphs).
