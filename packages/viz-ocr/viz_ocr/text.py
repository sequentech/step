# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Text normalisation: printed form (NFKC upper) and folded form (no diacritics)."""

from __future__ import annotations

import re
import unicodedata


def norm_name(s: str) -> str:
    """NFKC, uppercase, keep letters/space/hyphen/apostrophe, collapse spaces."""
    t = unicodedata.normalize("NFKC", s or "").upper()
    t = re.sub(r"[^\w\s'\-]", " ", t)
    t = re.sub(r"[\d_]", " ", t)
    return re.sub(r"\s+", " ", t).strip()


def fold(s: str) -> str:
    """Strip diacritics (Ñ -> N) after NFD; uppercase."""
    t = unicodedata.normalize("NFD", s or "")
    t = "".join(c for c in t if not unicodedata.combining(c))
    return unicodedata.normalize("NFC", t).upper()
