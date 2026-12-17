# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""viz_ocr: staged OCR of the Philippine passport VIZ middle name."""

__version__ = "0.1.0"

from .pipeline import default_config, run  # noqa: E402

__all__ = ["run", "default_config", "__version__"]
