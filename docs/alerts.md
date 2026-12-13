# Sound alerts

Alerts are part of a profile. They use the same expression language as
indicators and can play a built-in tone or a WAV/OGG file.

## Condition

An alert can be triggered in two ways:

- **formula** — `when` is an expression, as before;
- **threshold** — `indicator` points at an indicator on the canvas and the
  alert compares its displayed value with `value` using `condition` (`above` or
  `below`). The displayed value includes the indicator's formula and smoothing. The indicator may itself be a formula, so the list covers both
  simple fields and computed values. The settings window fills this mode from
  the canvas list with a «выше/ниже» choice and a number.

`when` wins if it is not empty. A threshold alert always has an empty `when`.
Deleting an indicator turns alerts that pointed at it into an equivalent
formula, so the alert keeps working.

```json
"alerts": [
  {
    "when": "",
    "indicator": 0,
    "condition": "above",
    "value": 8.0,
    "tone_hz": 880,
    "duration_ms": 200,
    "volume": 0.6,
    "repeat_ms": 2000
  },
  {
    "when": "endurance_min < 2",
    "file": "sounds/fuel-low.ogg",
    "volume": 0.8
  },
  {
    "when": "",
    "indicator": 1,
    "condition": "below",
    "value": 5.0,
    "file": "sounds/fuel-low.ogg",
    "volume": 0.8,
    "looped": true
  }
]
```

The third alert loops the file while the second canvas indicator stays below
5. The first one uses a formula, the third a threshold.

## Keys

| Key | Meaning |
| --- | --- |
| `when` | formula condition; empty for a threshold alert |
| `indicator` | 0-based index in `indicators`; the value is compared with `value` |
| `condition` | `above` or `below` (strict) |
| `value` | threshold in the indicator's own unit |
| `tone_hz` | built-in tone frequency, 80–4000 Hz |
| `duration_ms` | built-in tone length, 20–2000 ms |
| `file` | alternative to the tone: a WAV/OGG file, relative to the config directory or absolute |
| `volume` | 0.0–1.0; the player attenuates the signal, so 0.4–0.5 is a comfortable level and 1.0 is a reserve for quiet systems |
| `repeat_ms` | GUI «Частота повтора»: while the condition stays true, replay every N ms (50–60 000); absent/0 means only the rising edge |
| `looped` | loop the sound continuously while the condition stays true; `repeat_ms` is ignored |
| `enabled` | default `true`; a disabled alert is kept but never fires |

At most 32 alerts per profile. Empty conditions, threshold alerts whose
indicator no longer exists, and empty file paths are removed when the profile
is loaded.

## Triggers

- A condition that becomes true plays once (rising edge).
- With `repeat_ms`, it replays while the condition stays true.
- With `looped`, the tone or file plays continuously until the condition goes
  false (or the alert is disabled). For a tone, the duration is not used: a
  loop is a steady tone. For a file, the whole file repeats seamlessly, so a
  short warning is preferable.
- Leaving the aircraft, entering the hangar, switching profiles or aircraft
  resets the states and stops every loop, so a stale warning cannot fire on
  re-entry.
- Formula conditions are evaluated on the raw fields, once per telemetry frame.
  A threshold alert uses the indicator's displayed value, including its
  `smoothing_ms`, like a colour threshold.

## Sound files

The `config/sounds` folder is created next to the executable on first launch.
Put files there and reference them as `sounds/name.ogg`; absolute paths also
work.
The overlay decodes WAV and OGG Vorbis. Missing or undecodable files are logged
and skipped without stopping the overlay.

## Platform notes

Audio is Windows-only for now: `rodio`/`cpal` opens the default output device in
WASAPI shared mode, so the game keeps its own sound and volume. On Linux and
macOS the player is a no-op until an audio backend is added.

The overlay must be running for alerts to sound. The settings window has a
**Проверить** button per alert and reports whether an output device is available;
for a looped alert the test plays one shot, not the loop. There is no
text-to-speech; the sound is either a tone or a file.
