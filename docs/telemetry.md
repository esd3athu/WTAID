# Telemetry notes

Everything here describes the *observed* behaviour of the game's local HTTP API.
It is undocumented and changes without notice, so this file is a log of what we
have confirmed, not a specification.

## Endpoints

The game serves a read-only HTTP API on `127.0.0.1:8111` while it is running.

| Path | Content | Used by |
| --- | --- | --- |
| `/indicators` | instrument telemetry, 65 fields, about 1.8 KB | HUD |
| `/state` | flight model: TAS, IAS, load factor, flaps, engines, about 450 B | HUD |
| `/map_obj.json` | positions of all objects on the map | planned (radar) |
| `/map_info.json` | map grid and size | planned |
| `/hudmsg?lastEvt=&lastDmg=` | event and damage feed | planned (kill feed) |
| `/mission.json` | mission objectives | planned |
| `/` | interactive mini-map page | not used |

The two telemetry endpoints are complements, not alternatives:

* `/indicators` is high precision but describes *instruments*: airspeed is an
  equivalent speed in the actual air, altitude is in **feet**, and there is no
  load factor.
* `/state` is rounded to integers but describes the *flight model*: true
  airspeed, indicated airspeed (against the standard atmosphere), load factor
  (`Ny`), flaps, gear and per-engine values are all there.

`wtaid-tools capture` fetches both in the same poll, so one frame is one instant. If
`/state` is missing (an older build, or `--no-state`) the recording still works
and the HUD falls back to the instrument fields alone.

## Polling

- The payload is a snapshot, not a delta: every poll returns the full state.
- Nothing tells you the server's update rate. Measured: 19.95 Hz during a test
  flight, about 12 Hz with the game window unfocused. 20 Hz is the default; it is
  smooth enough for AoA and vertical speed without loading the game.
- `/indicators` and `/state` change at the same cadence. Fetching both costs two
  loopback requests and roughly 2.3 KB per frame.
- When the player is not in an aircraft (hangar, loading screen, tank battle,
  spectator) the server still answers, but the payload shrinks to a single field:
  `{"valid": false}` (18 bytes). That is not an error, but it is also not flight
  data — `wtaid-tools capture` refuses to call such a recording a success.
- When the game is closed the connection is refused immediately. The poller
  backs off exponentially up to one second instead of spinning.

## Key normalisation

Both endpoints use the same rules, because `/state` puts units and engine numbers
in the key names (`"TAS, km/h"`, `"RPM 1"`, `"oil temp 1, C"`).

| Raw key | Name | Unit |
| --- | --- | --- |
| `"Oil Temp, C"` | `oil_temp` | `c` |
| `"Vy, m/s"` | `vy` | `m/s` |
| `"flaps, %"` | `flaps` | `%` |
| `"fuel_cons, kg/min"` | `fuel_cons` | `kg/min` |
| `"aileron, elevator, rudder"` | `aileron,elevator,rudder` | — |
| `"AoA"` | `aoa` | — |
| `"TAS, km/h"` | `tas` | `km/h` |
| `"RPM 1"` | `rpm_1` | — |
| `"throttle 1, %"` | `throttle_1` | `%` |

Rules:

1. The key is split on commas.
2. If the last segment is a known unit, it is recorded as the unit and removed
   from the name. Unknown suffixes stay part of the name, so a missed unit
   degrades to a longer field name instead of a wrong value.
3. The name is lowercased and whitespace runs become `_`.
4. If two raw keys normalise to the same name, the first one in the payload wins
   so the result does not depend on key order.

Values stay untouched. Numeric strings (`"2350"`) are accepted where a number is
expected. `null` and missing both read as "no value"; the difference is visible
in the raw value and in recordings.

## Robustness

- `NaN`, `Infinity` and `-Infinity` are replaced with `null` before parsing.
  They are not valid JSON and would otherwise make an entire frame unreadable.
- Unknown fields are never dropped: they are kept in the parsed payload and in
  recordings, which is how new fields get discovered after a patch.
- A failed `/state` request does not discard the `/indicators` frame.
- `read_to_string` limits and timeouts protect against a hung server.

## Verified schema: `/indicators`

Measured on game **2.61.0.55**, aircraft `f_16a_block_15_adf` (F-16A ADF),
1795 frames over 90 s at 19.95 Hz. All 65 fields were present in every frame.

The payload is pretty-printed JSON. Every value is a number except `valid`
(bool), `type` and `army` (strings).

### Identity

| Field | Type | Meaning |
| --- | --- | --- |
| `valid` | bool | player is in an aircraft |
| `type` | str | internal id, e.g. `f_16a_block_15_adf` |
| `army` | str | vehicle class, e.g. `air` — **not** the nation |

### Motion

| Field | Unit | Meaning | Confidence |
| --- | --- | --- | --- |
| `speed` | m/s | indicated (equivalent) airspeed, instrument feed | proven, see below |
| `mach` | mach | Mach number from the actual speed of sound | proven, see below |
| `altitude_10k` | ft | full altitude | proven |
| `altitude1_10k` | ft | same as `altitude_10k` | proven |
| `altitude_hour` | ft | `altitude_10k` mod 10 000 | proven |
| `altitude_min` | ft | `altitude_10k` mod 1 000 | proven |
| `altitude1_min` | ft | same as `altitude_min` | proven |
| `vario` | m/s | vertical speed, same as `Vy` in `/state` | proven |
| `aoa` | deg | angle of attack; meaningless near zero speed | high |
| `turn` | rad/s | heading rate, matches d(`compass`)/dt | proven |
| `aviahorizon_pitch` | deg | pitch, **positive = nose down** | proven |
| `aviahorizon_roll` | deg | roll, positive left wing down | sign needs a visual check |
| `compass` | deg | heading | high |
| `bank` | ? | unidentified: correlates with heading, not with roll | **do not use** |

### Engine

| Field | Unit | Meaning |
| --- | --- | --- |
| `rpm` | rpm | engine rpm |
| `throttle` | 0..1.1 | 1.1 is afterburner |
| `water_temperature` | 0.1 °C | raw 954 means 95.4 °C |
| `oil_pressure` | 0..1 | normalised gauge, constant 1.0 in the capture |
| `fuel` | kg | remaining fuel, three decimals |
| `fuel_consume` | kg/min | fuel flow |

### Controls and systems

| Field | Unit | Meaning |
| --- | --- | --- |
| `stick_ailerons`, `stick_elevator` | -1..1 | stick position |
| `pedals` | -1..1 | rudder; `pedals1`..`pedals6` are aliases |
| `trimmer` | -1..1 | trim |
| `gears` | 0..1 | gear extension; `gears1` is an alias |
| `gear_lamp_down`, `gear_lamp_up`, `gear_lamp_off` | 0/1 | lamps |
| `airbrake_lever`, `airbrake_indicator` | 0..1 | airbrake |
| `clock_hour`, `clock_min`, `clock_sec` | | in-game clock |
| `weapon2`, `weapon4` | 0 | always 0 in the capture |
| `blister1`..`blister12` | 0..1 | unidentified, always equal |

### Duplicates and drums

Real duplicates (same value, different cockpit instrument):
`aoa` = `aoa_indexer1..3`, `fuel` = `fuel1`, `gears` = `gears1`,
`compass` = `compass1`, `throttle` = `throttle_1`,
`airbrake_lever` = `airbrake_indicator`, `altitude1_10k` = `altitude_10k`,
`altitude1_min` = `altitude_min`. `pedals` and `pedals1..6` differ only in the
fourth decimal.

The three `altitude_*` names are **not** duplicates. They are digits of one
altimeter counter in feet:

```text
altitude_10k = 24266.37   full value
altitude_hour =  4266.37   mod 10 000
altitude_min  =   266.37   mod 1 000
```

Below 10 000 ft `altitude_hour` equals `altitude_10k`, which is why the first
capture looked like it had duplicates. Use `altitude_10k` and convert to metres
with `0.3048`.

## Verified schema: `/state`

| Field | Unit | Meaning |
| --- | --- | --- |
| `valid` | bool | player is in an aircraft |
| `H, m` | m | barometric altitude |
| `TAS, km/h` | km/h | true airspeed |
| `IAS, km/h` | km/h | indicated airspeed |
| `M` | mach | Mach number |
| `AoA, deg` | deg | angle of attack |
| `AoS, deg` | deg | angle of sideslip |
| `Ny` | g | **load factor** |
| `Vy, m/s` | m/s | vertical speed |
| `Wx, deg/s` | deg/s | angular rate, axis unidentified (0 in level flight) |
| `Mfuel, kg` | kg | current fuel |
| `Mfuel0, kg` | kg | fuel capacity (6393 for this F-16) |
| `aileron, %`, `elevator, %`, `rudder, %` | % | control positions |
| `flaps, %`, `gear, %`, `airbrake, %` | % | surface positions |
| `throttle N, %` | % | 110 means afterburner |
| `power N, hp` | hp | 0 for jets |
| `RPM N` | rpm | engine rpm |
| `manifold pressure N, atm` | atm | 1.0 for jets |
| `oil temp N, C` | °C | oil temperature |
| `thrust N, kgs` | kgf | thrust |
| `efficiency N, %` | % | propeller efficiency, 0 for jets |

`valid` is the authority on whether the player is in an aircraft. In the hangar
some builds keep `/indicators` `valid` true with a zeroed aircraft, so the HUD
prefers `/state` `valid` whenever the body is present, and additionally treats a
frame with fully extended landing gear and zero fuel as parked. Airspeed is not
used for this: in the hangar it can jitter between 0 and 1 m/s.

`N` is the engine number, 1-based. Only a single-engine jet was verified; the
multi-engine path is covered by a synthetic unit test. The values are rounded
(altitude to metres, speeds to km/h, `M` to 0.01), so use `/state` for values
that do not exist elsewhere and `/indicators` when precision matters.

## Evidence for the units

The decisive check is a single poll where both bodies describe the same instant:

| `/state` | `/indicators` | Relation |
| --- | --- | --- |
| `IAS, km/h` = 946 | `speed` = 262.921783 | ×3.6 = 946.5 ✓ |
| `TAS, km/h` = 1119 | — | /indicators has no TAS |
| `M` = 0.95 | `mach` = 0.946989 | equal ✓ |
| `H, m` = 3363 | `altitude_10k` = 11024.691 | ×0.3048 = 3360.3 ✓ |
| `Vy, m/s` = 85.5 | `vario` = 85.463 | equal ✓ |
| `Mfuel, kg` = 2908 | `fuel` = 2908.08 | equal ✓ |
| `RPM 1` = 13100 | `rpm` = 13099.996 | equal ✓ |
| `throttle 1, %` = 110 | `throttle` = 1.1 | ×100 ✓ |
| `oil temp 1, C` = 94 | `water_temperature` = 954.3 | ÷10 = 95.4 ✓ |

The high-altitude fixture is the one that makes IAS and TAS impossible to
confuse: at 24 266 ft, `speed` = 307.54 m/s (1107 km/h) while `TAS, km/h` = 1630.
That is a 47% difference, and the fixture is in the test suite.

**`speed` is equivalent airspeed in m/s, not TAS.** An earlier note in this file
claimed TAS. That was wrong, and the test that "proved" it passed by accident: at
1100 m the IAS→TAS density factor (1.06) and the feet→metre altitude error nearly
cancel, so reading `speed` as TAS in metres matched the ISA sound speed within
the 3 m/s tolerance. The `/state` cross-check and the 24 000 ft frame are
unambiguous.

**The two endpoints use two different atmospheres.** This is the one place
where they genuinely disagree, and the disagreement disappears at altitude.
Over the 90 s sortie (1795 paired frames) each endpoint fits its own model to
rounding:

- `/indicators` (the instrument feed): `mach = TAS / a(T_actual)` and
  `speed = TAS * sqrt(rho_actual / rho0)`, which is the same as
  `speed = mach * sqrt(γ * p_ISA(H) / rho0)`. The temperature recovered from
  `T = TAS² / (γ R mach²)` is about 22 K above ISA below 1 km and 3 K above 6 km
  — a warm ground layer.
- `/state` (the summary feed): `IAS = TAS * sqrt(rho_ISA(H) / rho0)` and
  `M = TAS / a_ISA(H)`, fitting to 0.4 km/h and 0.003 respectively, which is
  rounding.

The two coincide when the air is at ISA temperature, which is why the paused
24 266 ft fixture shows `speed * 3.6` = 1107 against `IAS` = 1106, and
`mach` = 1.455 against `M` = 1.45. At 580 m in the same sortie they do not:

| Frame at 580 m, Mach ~0.5 | `/indicators` | `/state` |
| --- | --- | --- |
| airspeed | 586 km/h | 645 km/h |
| Mach | 0.49 | 0.55 |

Both numbers are correct for their own atmosphere; mixing them is not. The HUD
takes the whole airspeed group from `/state` — IAS, Mach and TAS — so the numbers
on screen always belong to one model:

- `/state`: IAS, Mach, TAS, `Ny`, altitude, `Vy`, AoA, flaps, gear, airbrake and
  per-engine values;
- `/indicators`: attitude (heading, pitch), fuel flow, coolant temperature, and
  the fallback for IAS/Mach when a recording has no `/state`;
- never pair `speed` with `/state` `M`, or `/state` `IAS` with `mach`.

The cost is precision: `/state` rounds IAS to 1 km/h and Mach to 0.01, and
normalises both to ISA. On the warm low-altitude frames the HUD therefore shows
645 km/h and M 0.55 where the instrument feed says 586 and 0.49.

**No compressibility correction anywhere.** Both airspeeds stay on the
incompressible `sqrt(rho0/rho)` curve to 0.05% even at Mach 1.45: they are
equivalent, not calibrated, airspeed.

The 8 low-altitude frames are checked in as `low_altitude_f16.jsonl`, and three
tests pin the relations: `state_ias_is_standard_atmosphere_equivalent_airspeed`,
`state_mach_uses_the_standard_atmosphere` and `speed_uses_actual_density_not_isa`.

**`fuel` is kg and `fuel_consume` is kg/min.** `fuel` has three decimals while
`Mfuel` in `/state` is rounded to whole kilograms. 457.7 kg burned over 90 s is
305.2 kg/min, and the mean reported `fuel_consume` is 305.1 kg/min. F-16 internal
fuel is about 3.2 t, which matches the 2843–3301 kg range.

**`vario` is m/s.** It equals `Vy, m/s` to 0.02 m/s, and differs from the
derivative of the altitude by 5.4 m/s when the altitude is converted from feet,
against 76.8 m/s if the same numbers are read as metres.

**`aviahorizon_pitch` is positive nose down.** In the capture the aircraft climbs
while pitch reads about -12° and sinks while it reads about +2°.

## What the endpoints do not contain

In `/indicators`:

- **TAS, the ISA `IAS` of `/state`, load factor, flaps, oil temperature,
  manifold pressure, power, thrust** — none of them. All are in `/state`.
  `speed` is an equivalent airspeed too, but relative to the actual air, and it
  is not the same number (`docs/telemetry.md#evidence-for-the-units`).
- An altitude field literally called `altitude` does not exist; use
  `altitude_10k` (feet).

Still unidentified, do not use: `blister1..12`, `weapon2`, `weapon4`.

`Wx` is used as roll rate and `aviahorizon_roll` (fallback `bank`) as roll
angle, matching WTRTI. The sign and scale of `Wx` are not verified yet;
`bank` is stable over a whole flight but does not track roll or turn.

Open questions:

- Does `/state` exist in older game versions? Unknown. Capture tolerates its
  absence, so check `wtaid-tools stats` for the `state` line after a patch.
- Multi-engine numbering is only tested synthetically.
- Whether propeller aircraft report `flaps` in `/indicators` is unverified — the
  F-16 has automatic flaps and reports none there.

## HUD readout

`Readout` in `crates/wtaid-telemetry/src/hud.rs` is the only place that decides
which endpoint feeds which indicator. The overlay renders that struct and never
parses a payload itself.

| HUD field | Source | Raw field | Stored unit | Variant |
| --- | --- | --- | --- | --- |
| IAS | `/state` | `IAS, km/h` | m/s | km/h |
| Mach | `/state` | `M` | mach | — |
| TAS | `/state` | `TAS, km/h` | m/s | km/h |
| altitude / radar altitude | `/state` | `H, m`, `RALT, m` | m | ft |
| vertical speed | `/state` | `Vy, m/s` | m/s | km/h |
| load factor | `/state` | `Ny` | g | label `G` |
| AoA / AoS | `/state` | `AoA, deg`, `AoS, deg` | deg | — |
| roll rate | `/state` | `Wx, deg/s` | deg/s | — |
| control surfaces | `/state` | `aileron, %`, `elevator, %`, `rudder, %` | % | — |
| fuel | `/indicators` | `fuel` (fallback `Mfuel, kg`) | kg | — |
| fuel capacity | `/state` | `Mfuel0, kg` | kg | percentage field |
| flaps / gear / airbrake | `/state` | `flaps, %`, `gear, %`, `airbrake, %` | % | — |
| engines | `/state` | `throttle N, %`, `RPM N`, `thrust N, kgs`, `oil temp N, C`, `water temp N, C`, `head temp N, C`, `manifold pressure N, atm`, `power N, hp`, `efficiency N, %`, `pitch N, deg`, `mixture N, %`, `compressor stage N` | % / rpm / kgf / °C / atm / hp / % / deg | per engine 1–8 |
| heading / pitch / roll angle | `/indicators` | `compass`, `aviahorizon_pitch`, `aviahorizon_roll` (fallback `bank`) | deg | — |
| mixture / radiator / oil radiator | `/indicators` | `mixture`, `radiator`, `oil_radiator` | % | scale is normalised |
| wing sweep / nozzle | `/indicators` | `wing_sweep`, `wing_sweep_lever`, `nozzle` | % / deg | — |
| fuel flow | `/indicators` | `fuel_consume`, gauge fallback | kg/min | — |
| endurance | derived | `fuel / flow` | min | — |
| water / head temperature | `/state` per engine, `/indicators` fallback | `water temp N, C`, `head temp N, C` | °C | — |
| turn rate / radius / energy / glide | derived | TAS, Ny, altitude, Vy | °/s / m / J/kg / m | — |
| acceleration / SEP | derived | d(TAS)/dt, d(energy)/dt | m/s² / m/s | needs the previous frame |
| WEP time | derived | time at throttle ≥ 110 % | s | drawn `m:ss` |

### Fuel flow when the game reports zero

Some aircraft always report `fuel_consume` = 0, so a HUD cannot rely on it. The
fallback differentiates the fuel gauge (`FuelMonitor` in
`crates/wtaid-telemetry/src/fuel.rs`):

- keep the last 8 s of `fuel` samples;
- compare the newest with the oldest sample that is at least 4 s old;
- `flow = (fuel_then - fuel_now) / elapsed`, kg/min, clamped at zero;
- an increase of more than 0.5 kg between frames (refuel, respawn) or a gap in
  the data restarts the window;
- `endurance = fuel_now / flow`, minutes. A constant gauge means zero flow and
  no endurance.

The monitor prefers a positive reported flow and only falls back to the gauge
when the report is zero or absent. The gauge reads `/indicators` `fuel` (three
decimals); `/state` `Mfuel` is whole kilograms and is only a fallback, because
one kilogram of rounding is ±15 kg/min of noise over a four-second window.

The window is deliberately long: at 20 Hz a 4 s span is 80 samples, so the
result follows a throttle change with a few seconds of lag but does not jitter.
On the paused recording it reports 367.51 kg/min from `fuel_consume` and
1752.266 kg of fuel, i.e. 4.77 minutes of endurance.

Units are metric everywhere: speed in m/s with a km/h variant, altitude in
metres with a feet variant, mass in kilograms, temperature in °C. No knots, no
pounds, no feet per minute.

When `/state` is missing (schema 1 recording, `capture --no-state`, an older game
build) IAS and Mach fall back to `speed` and `mach`, and TAS, `Ny` and flaps are
absent — the overlay hides those indicators. The fallback only runs when the
preferred source has nothing; it is not a second airspeed model.

## Checking a new patch

```console
$ wtaid-tools stats sortie.jsonl
```

prints frame count, sample rate, the `valid` ratio, how many frames carried
`/state`, and a min/max/mean table for every field of both endpoints, marking
fields that appear in only some frames. Compare it with the tables above after a
game update: a changed unit shows up as a shifted range, a new field shows up as
a new row, a removed one disappears.

The contract tests in `crates/wtaid-telemetry/tests/real_capture.rs` run on the
two checked-in captures and fail if a unit changes:

```console
$ cargo test --all
```

## Recording format

One JSON object per line, UTF-8, `\n` terminated. Schema 2.

Header, written once:

```json
{
  "schema": 2,
  "kind": "header",
  "app": "wtaid/0.1.0",
  "source": "http",
  "endpoint": "http://127.0.0.1:8111/indicators",
  "state_endpoint": "http://127.0.0.1:8111/state",
  "started_at_ms": 1767000000000
}
```

Frame, one per poll:

```json
{
  "schema": 2,
  "kind": "frame",
  "seq": 42,
  "t_ms": 1767000002097,
  "body": "{\"valid\":true,...}",
  "state": "{\"valid\":true,...}"
}
```

`body` and `state` are the response texts exactly as received, escaped as JSON
strings. That keeps recordings replayable after the parser changes, and lets
tests assert on what the game actually sent rather than on a round-tripped
structure.

`schema` 1 recordings have no `state_endpoint` and no `state`; they still load,
and `wtaid-tools stats` reports zero frames with `/state`.

Each frame is flushed when written, so a crash or Ctrl+C loses at most the frame
in flight. A final partially written line is ignored on load.
