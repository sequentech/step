# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Make `pytest` from tools/ocr-debug import the tool modules and packages/viz-ocr."""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
for p in (HERE, HERE.parent.parent / "packages" / "viz-ocr"):
    if str(p) not in sys.path:
        sys.path.insert(0, str(p))
