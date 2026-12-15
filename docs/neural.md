# Reading HUD numbers with a local model

The calibrated glyph templates in [`glyphs.md`](glyphs.md) are fast and
deterministic, but they need a clean silhouette and a calibration per colour and
size. This is the alternative: a small neural OCR model that reads the crop as
text. It is local, about 12 MB of model files, and nothing is uploaded.

The engine is [ocrs](https://github.com/robertknight/ocrs), which runs ONNX
models through `rten`, pure Rust. Its published recognition model knows Latin
letters and digits; counters only need digits, and `wtaid-tools neural` asks the
recogniser for `0-9` only, so it cannot invent letters where a number is
expected.

## Models

The models are data files and are not in the repository. Download them once into
`wtaid_full\models`:

```powershell
.\download-ocr-models.ps1
```

The script fetches `text-detection.onnx` (2.5 MB) and `text-recognition.onnx`
(9.7 MB) from `https://ocrs-models.s3-accelerate.amazonaws.com/`, the release
host of the ocrs project (MIT/Apache-2.0). `--models DIR` points the command at
another directory.

## Usage

```powershell
# a fixed region, as in the glyph commands
.\wtaid_full\wtaid-tools.exe neural --region 230,222,40,24 --scale 2

# the same region found by its label anchor
.\wtaid_full\wtaid-tools.exe neural --anchor flare --region 40,180,320,120 --scale 2

# a screenshot instead of the live game
.\wtaid_full\wtaid-tools.exe neural --image panel.png --region 212,186,44,22 --scale 2

# keep the crop the model actually saw
.\wtaid_full\wtaid-tools.exe neural --image panel.png --region 212,186,44,22 --scale 2 --out crop.png
```

`--scale` upscales the crop first. The model was trained on text roughly 20–40
pixels tall: a 14-pixel HUD glyph needs `2`, a 28-pixel one reads best at `1`.
Without `--any-text` the output is digits only.

A single frame can still be misread (`336`, `169`, `30`), so the reader can be
compared with the glyph templates on the same crop and stabilised:

```powershell
.\wtaid_full\wtaid-tools.exe neural --template flare --region 230,222,40,24 --scale 2 --count 20 --track
```

`--segment` is the recommended mode for counters: the colour/luma segmenter from
the glyph reader finds the digit boxes, and the recognition model reads each box
on its own. The detection model is skipped, so it cannot split a digit into two
or merge a neighbour into the number; a crop takes 10–25 ms. Only the
recognition model is loaded.

```powershell
.\wtaid_full\wtaid-tools.exe neural --segment --anchor flare --region 40,180,320,120 --scale 2 --count 40 --track
```

`--template NAME` also reads the crop with the calibrated glyph set. When both
readers return the same text the value is accepted; when they disagree, or one
is empty, the tracker keeps the previous count instead of guessing. `--track`
prints the accepted value next to both readings:

```
[ 1] n=36       g=36  121 ms -> 36
[ 5] n=336      g=36  184 ms
[ 6] n=36       g=36  122 ms -> 36
```

A drop of more than three in one frame is also treated as a misread until it
repeats, so a single `30` cannot pull the counter down from `36`.

## In the overlay

The full build compiles `wtaid-overlay` with the `text` feature: a background
thread captures each text item's search area, finds the anchor, segments the
digits and recognises them, and the HUD draws the accepted value. The lite build
is compiled without it.

Text items are edited in the settings window, profile tab, section «Текстовые
индикаторы»: name, anchor, search area, scale, position, size, prefix and
suffix. **Выбрать в игре** fills the anchor and the search area from a frozen
game frame: drag a box around the digits, then around the label. Each item keeps
its own counter tracker, so a washed-out frame holds the previous number instead
of flickering.

The worker only reads while the telemetry says an aircraft is in play. Returning
to the hangar clears the drawn values and resets every tracker, so a rearm or a
new sortie starts without the previous numbers.

Requirements in the full folder: `models\text-recognition.onnx` (from
`download-ocr-models.ps1`), the anchor in `glyphs\`, and a saved profile with at
least one text item.

The reader starts lazily: without a visible text item the model is not loaded,
and removing every text item stops the worker and releases it. One window
capture is shared by all text items in a pass instead of one capture per item.

## What to expect

- about 150 ms per crop on a normal desktop; four to six reads per second at
  most, which is fine for counters;
- low contrast still hurts: a HUD that fades into a bright cloud may read
  nothing, and the previous value should be held (the overlay tracker does
  that);
- the labels (`ЛТЦ БКО`) are Cyrillic and are not read by this model; the anchor
  from [`glyphs.md`](glyphs.md) finds the row, and the model reads only the
  number.

## Overlay worker and comparison

The overlay runs the neural reader in a background worker and draws its result
as a text indicator. The worker keeps only the union of the configured search
rectangles from each captured frame (the HUD sits in the upper-left area), and
searches the anchor around its previous hit before falling back to the full
search band when rows shift. On a different game resolution it scales the search
band and anchor by the window height and adjusts the OCR upscale factor
automatically (the picker records the calibration resolution in the text item;
older items default to 1920×1080). `--base-scale` does the same for a manual
`wtaid-tools neural --anchor` call, and `wtaid-tools neural --template` compares
both readers on the same crop, and `--template` plus `--anchor` can be used to
choose the better reader per region.
