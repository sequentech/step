<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->
# viz-ocr

A staged OCR pipeline that reads the **middle name** from the visual inspection
zone (VIZ) of a Philippine passport data page. The PH MRZ has no middle name,
so the pipeline reads the printed field and uses the MRZ (surname and given
names, with check digits) to calibrate how far to trust that read.

The pipeline is pure Python and CPU only. It runs on Linux and macOS (arm64 and
x86_64). OCR uses PP-OCR ONNX models bundled in the `rapidocr` wheels
(Apache-2.0), so the models need no download.

## Use

```python
import viz_ocr

result = viz_ocr.run(open("page.jpg", "rb").read(), config=None, debug=True)
result["fields"]["middle_name"]  # {"value", "present", "conf", "source", "folded", ...}
result["tier"]                   # "A" | "B" | "C"
result["reasons"]                # why it is not A
```

`middle_name.present` takes one of three values:

| present | value | source | meaning | tier |
|---|---|---|---|---|
| `true` | the name | `viz_label+reread` or `viz_anchor_template+reread` | middle name read | A, B or C as below |
| `false` | `null` | `not_applicable_non_PHL` | the MRZ issuing state is not PHL, so there is no middle-name field | from the other fields |
| `false` | `null` | `label_empty` | the PH label is present with nothing under it (empty `MATERNALNAME` is valid) | from the other fields, so A is possible |
| `null` | `null` | `uncertain` | the guard rejected the candidate, or there is text under the label but no valid value | C |

On a PHL passport, a value is accepted only when it sits right under the
"Middle name / Panggitnang Apelyido" label. When the label is not found, the
line under the given names must also sit at the PH template slot
(`anchor.template_middle_mm`). The value must also not be a known field
value: label text, a nationality word (FILIPINO, ESPAÑOLA, …; template-anchored
candidates only), a date or month,
a sex marker, a line with digits, a repeat of the surname or given names, or a
line under another label (place of birth, authority, …).

`run()` never raises on bad input. A failing stage is reported in
`stages[i].error`, gets a line in `reasons`, and gives tier `C`.

Result keys: `stages` (`id`, `ms`, `notes`, `images` with base64 PNG, only when
`debug` is set), `mrz`, `lines`, `fields`, `calibration`, `tier`, `reasons`,
`image` (`w`, `h`, `cap_height_px`), `quality`, `timings_ms` and `pipeline`
(`version`, `config_sha256`, `rectify_mode`, `ocr_backend`).

## Install

```sh
python -m venv .venv && . .venv/bin/activate
pip install -e 'packages/viz-ocr[test]'
pytest packages/viz-ocr
python -m viz_ocr.bench 30        # accuracy over 30 synthetic variants
python -m viz_ocr.bench --hard    # low-res, heavy distortion, upside-down, strong glare
```

* Python 3.10 to 3.12 use `rapidocr-onnxruntime`. Python 3.13 and later use
  `rapidocr` v3 with `onnxruntime`, because the former has no wheels there.
  `pyproject.toml` selects the right one with environment markers, and
  `viz_ocr/ocr_engine.py` adapts to both APIs.
* `rapidocr-onnxruntime` pulls in `opencv-python`, which needs `libGL` on
  headless Linux. If `import cv2` fails, run
  `pip uninstall -y opencv-python && pip install --force-reinstall --no-deps opencv-python-headless`.
* Tesseract is optional. It joins the vote only when a `tesseract` binary is on
  `PATH`.

## Stages (`viz_ocr/pipeline.yaml`)

| id | what |
|---|---|
| decode | `cv2.imdecode` and a size range check |
| quality | blur (Laplacian variance) and glare (share of near-white, low-saturation pixels in HSV) |
| mrz_locate | blackhat and Scharr-x, horizontal close, Otsu, then `minAreaRect` per line and pairing of the two MRZ lines. Gives the band, the angle and px/mm (one 44-character line ≈ 111.76 mm). Tries 0°, 90° and 270°, and decides 0° vs 180° by reading line 2. |
| rectify | Estimates the page box from the MRZ (125 × 88 mm, MRZ at the bottom). Uses a page-edge homography when a quadrilateral matching the estimate is found (IoU ≥ 0.8), otherwise the MRZ similarity transform. |
| ocr | PP-OCR detection and recognition on the canonical page, with per-line confidence |
| mrz_read | OCRs the MRZ band and maps it to the charset A–Z, 0–9 and `<`. Rebuilds 2 × 44 by fixed pitch: the `<` glyph is learnt from line 1 itself, filler cells are found by NCC, and only letter runs are recognised. Then parses TD3 (check digits 7-3-1, positional O/0 and I/1 repair). |
| anchor | Fuzzy-matches (rapidfuzz) the VIZ lines to the MRZ surname and given names. The middle name is the next value line below the given names in the same column. Falls back to the "Middle name / Panggitnang Apelyido" label. |
| reread | Crops the middle-name box from native pixels (inverse homography), reads it raw and with CLAHE (plus Tesseract if present), and votes with the page read. Word spacing is checked against letter geometry. Ñ is restored only when a whole tilde blob sits over an N. Glare next to the field is measured. |
| normalise | NFKC and uppercase. Keeps the printed value (keeps Ñ) and a folded one (Ñ→N, no diacritics) |
| tier | **A**: calibration distances 0, all check digits OK and conf ≥ 0.90. **B**: distance ≤ 1 or conf ≥ 0.75. **C**: anything else. A is capped to B when the Ñ was restored by geometry rather than emitted by the recogniser, when word spacing was inferred, or when there is glare next to the field. |

The calibration distance is the Levenshtein distance between the folded VIZ
line and the MRZ name, with spaces ignored. Word gaps are checked separately by
geometry. `cap_height_px` is about 0.7 × the height of the middle-name
detection box in native pixels.

## Synthetic data

`viz_ocr/synth.py` renders a PH-passport-like page (not a replica). It has
bilingual labels, names with Ñ (PEÑA, NUÑEZ, CAÑETE), a valid TD3 MRZ, and
optional rotation, perspective, blur, glare, JPEG compression and downscaling.
`layout="compact"` mirrors `tools/ocr-debug/synth.py`. Only synthetic images
are used, and no images are committed.

## Known gaps

* Real passport fonts, colours, the security background and exact field
  positions are not measured yet. `rectify.mrz_left_mm` and `mrz_bottom_mm`
  must be calibrated on real pages.
* The PP-OCR charset has no Ñ. Ñ comes back only through the tilde detector,
  which caps the result at tier B.
* Nationality words are rejected only for template-anchored candidates, when
  no label was found. Directly under the label they are accepted (ESPAÑOL is
  a Filipino surname). The PH template slot is measured on synthetic pages
  only.
* Strong glare over the field gives tier C, and the anchor can land on another
  line. That is the correct outcome, but there is no retry with a second photo.
