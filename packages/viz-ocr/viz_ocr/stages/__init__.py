# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Pipeline stages. Each class is referenced by name from pipeline.yaml."""

from .anchor import Anchor
from .decode import Decode
from .mrz_locate import MrzLocate
from .mrz_read import MrzRead
from .normalise import Normalise
from .ocr import Ocr
from .quality import Quality
from .rectify import Rectify
from .reread import Reread
from .tier import Tier

REGISTRY = {c.__name__: c for c in (Decode, Quality, MrzLocate, Rectify, Ocr, MrzRead, Anchor,
                                     Reread, Normalise, Tier)}
