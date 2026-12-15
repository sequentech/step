# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Which product line this checkout tests: `ovcs` or `release-10.1`.

The battery's stories and libraries are the same files on both product branches of
sequentech/step. The one line of scripts/e2e/product names the branch's product; the
STEP_E2E_PRODUCT environment variable overrides it (the battery runner, run-battery.sh on
OVCS and run.sh on release 10.1, exports it into the driver). A case only one product supports carries the tag `product:<name>`, and every lane
runs with `--exclude product:<the other name>`. Libraries branch on product() only where
the products really differ.
"""

import os
from pathlib import Path

PRODUCTS = ("ovcs", "release-10.1")
FILE = Path(__file__).resolve().parents[3] / "product"
TAG_PREFIX = "product:"


def product():
    """The product under test: STEP_E2E_PRODUCT when set, otherwise scripts/e2e/product."""
    value = os.environ.get("STEP_E2E_PRODUCT", "").strip()
    source = "STEP_E2E_PRODUCT"
    if not value:
        source = str(FILE)
        try:
            value = FILE.read_text().strip()
        except OSError as error:
            raise ValueError(f"No product: STEP_E2E_PRODUCT is unset and {FILE} is unreadable ({error})") from error
    if value not in PRODUCTS:
        raise ValueError(f"Unknown product {value!r} in {source}; expected one of {', '.join(PRODUCTS)}")
    return value


def is_ovcs():
    return product() == "ovcs"


def other(name=None):
    """The product a run of `name` (default: this product) excludes."""
    name = product() if name is None else name
    if name not in PRODUCTS:
        raise ValueError(f"Unknown product {name!r}; expected one of {', '.join(PRODUCTS)}")
    (found,) = [item for item in PRODUCTS if item != name]
    return found


def tag(name=None):
    """The Robot tag of a case only `name` (default: this product) supports."""
    return TAG_PREFIX + (product() if name is None else name)


def products_of(tags):
    """The products named by a case's `product:` tags (empty: both products)."""
    return [str(item)[len(TAG_PREFIX):] for item in tags if str(item).startswith(TAG_PREFIX)]


def runs_here(tags, name=None):
    """Whether a case with these tags runs for `name` (default: this product)."""
    return other(name) not in products_of(tags)


if __name__ == "__main__":
    # `python3 product.py` prints the product; `--exclude` the tag every lane of it leaves out.
    import sys

    print(tag(other()) if sys.argv[1:] == ["--exclude"] else product())
