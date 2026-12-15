# HUD numbers without OCR

Windows OCR reads a page of text well and a 19 px game font badly: the glow
around each glyph turns into a blob that swallows neighbouring letters, and
bloom fills the counters inside `0` and `8` until they are identical. That is
not a tuning problem, the pixels are gone.

A HUD is a much easier problem than a page of text. The font, the size and the
wording are fixed, and the value repeats thousands of times. So instead of
recognising text in general, WTAID calibrates the glyphs once from the game
itself and then matches them.

## Calibrate

Select a region that contains **one line of digits**, tightly: the whole digit
is inside the region, nothing else is. Then say what it reads:

```powershell
# the two countermeasures counters: ЛТЦ (flares) and ДО (chaff)
.\target\release\wtaid-tools.exe glyphs calibrate --region 230,222,40,24 --text 36 --name flare
.\target\release\wtaid-tools.exe glyphs calibrate --region 230,245,40,24 --text 128 --name chaff
```

`flare` and `chaff` are the usual English names for ЛТЦ and ДО.

The templates are saved to `config/glyphs/<name>.json` next to the executable; `--path FILE`
puts them elsewhere. Calibrating the same name again **merges** the new glyphs,
so you can start with `36` and later add `128`; `--replace` throws the old set
away.

The text may contain any characters, not only digits: `--text "ЛТЦ"` works too,
as long as the region has exactly one line. Whitespace in `--text` is ignored.

Calibration from a screenshot, without the game running:

```powershell
.\target\release\wtaid-tools.exe glyphs calibrate --image crop.png --text 36 --name flare
```

## Read

```powershell
# one capture
.\target\release\wtaid-tools.exe glyphs read --region 230,222,40,24 --name flare --verbose

# follow a counter for twenty seconds
.\target\release\wtaid-tools.exe glyphs watch --region 230,222,40,24 --name flare --count 40 --interval-ms 500
```

`--out read.png` saves the captured region, `read.ink.png` the luminance mask
and `read.colour.png` the colour mask, which is the fastest way to understand a
bad reading.
`watch --out-dir frames` saves up to twenty frames whose reading had a low score
or a `?`, so a bad moment can be inspected afterwards instead of guessed.

`watch` prints one line per capture: the decoded value, the tracker's verdict
(`accepted`, `same`, `rejected`), the match confidence and the elapsed time.
`--allow-rise N` accepts a rise of up to `N` (after a rearm); by default every
rise is rejected, because counters only fall. A change with a score below
`--min-score` (0.75 by default) is ignored until it repeats three times, and so
is a reading with a different number of digits: a red reticle, a cloud or a
glare crossing the panel cannot make the HUD jump.

## Colours

The HUD colour is a setting: cyan, blue, red, green, white, grey. Calibration
learns the direction in which the glyphs differ from their background and stores
it with the templates, so every colour works after calibrating under it. The
reference screenshots in `samples/` (cyan, blue, red, green, white over sky and
terrain) all calibrate and read their values at 1.00.

Templates from one colour usually read another (the silhouettes are colourless),
but a digit can be misread when the segmentation differs slightly, so calibrate
under the colour you actually fly with. Changing the HUD colour or the HUD scale
means calibrating again.

## A panel that moves

The instrument panel is a list whose rows shift when a line appears or
disappears: at low speed the Mach row hides and everything below it moves up one
line, so a fixed region would read the neighbouring row. A label anchor fixes
that: calibrate the label next to the digits once, and every frame the label is
found again and the digits are read where they now are.

```powershell
# 1. the digits, as before
.\target\release\wtaid-tools.exe glyphs calibrate --region 230,222,40,24 --text 36 --name flare

# 2. the label and where its digits sit (window coordinates)
.\target\release\wtaid-tools.exe glyphs anchor calibrate --label-region 40,222,120,22 --value-region 230,222,40,24 --name flare

# 3. a search band tall enough for the rows to move; the value area must be inside it
.\target\release\wtaid-tools.exe glyphs watch --anchor flare --region 40,180,300,120 --name flare --count 60
```

The label region must contain **only the label** (`ЛТЦ БКО`), the value region
**only the digits**, and the search region both plus some slack above and below
for the rows to move. `read --anchor` works once, `watch --anchor` prints where
the label was found and at which scale (`label=+x+y+x1.00`) so drift is visible.

The label is searched at 0.85–1.15 of the calibrated size and the value offset
scales with it, because the HUD scale changes with the aircraft and the view.
At another game resolution the base size is first scaled by the window-height
ratio (2K/4K), then searched in the same ±15% band.
`--anchor-min-score` (0.45 by default) decides how sure a label match must be;
weak frames are reported as `label not found (best …)` and, with `--out-dir`,
saved as `label-NNN.png` together with their masks.

The label is matched as a colour-distance patch with normalised correlation, not
as a binary mask: a threshold that suits the small label region does not suit a
large search band, and correlation does not need one. `glyphs anchor list` shows
the anchors in the config directory.

## How it works

1. Three **signals** are computed from the region:
   - darkness: how much darker a pixel is than a blurred copy of the region
     (removes the sky gradient and the glow);
   - colour: the largest per-channel difference from a blurred copy. The HUD
     colour is a setting (cyan, red, green, white), so no hue is assumed; over
     terrain, water or a horizon the glyph usually differs in some channel even
     when its luminance matches the scenery;
   - brightness: the complement of the first, for a panel that highlights a row;
   - projection: the colour difference projected onto a direction learned from
     the glyphs at calibration. The HUD colour is uniform, the scenery is not:
     this is what keeps a red HUD readable over green fields and a blue one over
     brown ground, where the plain colour distance is swamped.
2. Each signal is cut into a lenient mask (12% of the 98th percentile for
   luminance, 30% for colour, at least 6 levels). A lenient cut matters: a
   tight one turns an outlined digit into loose fragments. Enclosed holes are
   then filled, so a glyph drawn as an outline becomes the same solid silhouette
   as one drawn solid. Overlapping fragments are merged, boxes far taller or
   shorter than the calibrated font are dropped, runs longer than 85% of the
   frame (a horizon, a panel border, the straight part of a reticle) are erased,
   and a component wider than 1.45 glyph widths is cut at the column with the
   least contrast.
3. Each glyph silhouette is scaled into a 24×32 grid.
4. It is compared with every template by **normalised cross-correlation**, with
   ±1 pixel shifts. All three signals are read and the best reading wins.
5. Close alternatives are kept, and the previous value breaks the tie: a
   counter at `128` whose last glyph matches `0` and `8` almost equally is read
   as `128`, not `120`, because a drop of eight in one frame is unlikely.

Calibration needs a frame where the glyphs are separate components under one of
the signals; it picks the first signal that finds exactly the number of symbols
you typed. The reader splits welded digits using the calibrated width.

## Limits

- Templates belong to one font size. Change the game resolution or the HUD
  scale and calibrate again (the glyphs become different pixels).
- Calibration needs a region with exactly one line and every character of the
  text must be found; otherwise the command says how many glyphs it saw.
- A counter whose digits are filled by bloom cannot be distinguished by shape
  alone; the tracker handles it through the sequence, but if values jump the
  counter may freeze until the reading becomes plausible again. Raising the
  in-game HUD scale or resolution is the real fix.
- The panel's opacity and the background behind it change constantly; the
  correlation handles that, but a glyph that fades into the background entirely
  cannot be read. `--out read.ink.png` shows how much contrast is left.
- The region should contain the digits only. Icons, damage marks and moving
  backgrounds inside the region produce components that are matched as glyphs.
- Calibrate every character the region can show. An unknown glyph whose outline
  fits some template (say, `8` against a bold `6`) is not flagged; only a glyph
  that matches nothing well becomes `?`. Calibrating `36`, then `128`, then
  `0457` with `merge` covers all ten digits in three captures.

## Possible improvements

- several samples per character, averaged, to survive small lighting changes.
