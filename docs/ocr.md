# Screen text (OCR)

Experimental. The first step is a CLI probe: it captures one region of the game
window and prints the recognised text. HUD text items and a region picker in the
settings window are the next step.

## Requirements

- Windows 10/11 with an OCR language pack installed (Windows usually ships one
  for the display language);
- War Thunder in borderless or windowed mode; exclusive fullscreen may refuse
  Windows Graphics Capture;
- the game window title must contain the `--window` substring.

## Usage

```powershell
# print the text inside a 400x60 region at (100,100) of the game window
.\target\release\wtaid-tools.exe ocr --window "War Thunder" --region 100,100,400,60

# also save the crop to inspect what was captured
.\target\release\wtaid-tools.exe ocr --region 100,100,400,60 --out crop.png

# which OCR languages are installed
.\target\release\wtaid-tools.exe ocr --languages

# force a language when the HUD text is not the display language
.\target\release\wtaid-tools.exe ocr --region 100,100,400,60 --lang ru-RU

# show every attempt with its score, language and variant
.\target\release\wtaid-tools.exe ocr --region 50,210,400,60 --verbose

# save every preprocessing variant for inspection
.\target\release\wtaid-tools.exe ocr --region 50,210,400,60 --dump-variants variants
```

The region is in physical pixels of the captured window image, not screen
coordinates. Use the PNG output to find the right rectangle: adjust x/y/width/
height until the crop contains only the text you want.

## How it works

- Windows Graphics Capture captures the **game window**, so the WTAID overlay is
  not part of the image;
- the region is cropped and converted to BGRA;
- the crop is preprocessed into eleven variants: raw, contrast-stretched grey
  and its inverse, local-mean (adaptive) binary and its inverse, "shape"
  binaries (a blurred copy minus the crop, thresholded at 60% and 75% of its
  98th percentile, so the glow is cut instead of binarised into blobs that
  merge neighbouring letters) and their inverses, plus global Otsu binary and
  its inverse; grey variants are upscaled 2-4x and every variant gets a white
  or black margin, because OCR reads text touching an edge worse;
- every installed Windows.Media.Ocr engine (or the `--lang` list) recognises
  every variant;
- the candidate with the highest score wins: two points per letter or digit,
  minus one per punctuation mark, plus a point per Cyrillic letter when the
  engine's language is Cyrillic, so the Russian engine beats the English one on
  Russian HUD labels;
- nothing leaves the machine; there is no upload and no game process access.

The largest visible window whose title contains `--window` is used (the launcher
and the game often share a name).

## Limitations

- Windows-only in this build;
- OCR is not free: expect tens to hundreds of milliseconds for a small crop, so
  it will update a few times per second, not at telemetry rate;
- trying every engine on every variant is slow by design: a probe can take up
  to a second. The overlay will pin one engine and one variant once calibrated;
- an empty result prints a hint plus the best few attempts instead of a blank
  line, so a partial read is visible; `--verbose` lists all attempts with
  scores, `--out` saves the crop, `--dump-variants DIR` saves every variant;
- the game must not be in exclusive fullscreen;
- the region should contain text only; icons and moving graphics confuse OCR;
- small counters inside digits can be filled by the HUD's bloom: at 19 px text
  height a `0` and an `8` both look nearly solid, so a count may be misread.
  Raising the in-game HUD scale or the game resolution gives the OCR more
  pixels and fixes that better than any preprocessing.

## Numbers

For counters and other numbers, OCR is the wrong tool: see
[`glyphs.md`](glyphs.md). Calibrate the glyphs once and read them by template
matching instead.

## Next

1. Profile OCR regions and text items, rendered by the overlay like indicators.
2. A preview panel in the settings window: capture, crop image, OCR result.
3. A region picker (drag on a screenshot) and user-tunable preprocessing:
   choose the winning variant and engine per region once a probe shows what
   works.
