<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->
# viz-ocr

Staged OCR pipeline that reads the **middle name** from the visual inspection
zone (VIZ) of a Philippine passport data page. The PH MRZ carries no middle
name, so we read the printed field and use the MRZ to calibrate.

```python
import viz_ocr
result = viz_ocr.run(open("page.jpg", "rb").read(), config=None, debug=True)
result["fields"]["middle_name"]  # {"value", "conf", "source", "folded", "agree"}
result["tier"]                   # "A" | "B" | "C"
```

See `viz_ocr/pipeline.yaml` for the stage list and parameters. WIP; details in the PR.
