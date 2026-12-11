# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Robot listener for a lane: free space before each suite, and the run root's size and removal at the end.

When the disk holding the run root falls below STEP_E2E_SUITE_MIN_FREE_MB the next suite starts
with a fatal error naming the free space, so a leak stops the lane once instead of failing every
later case with ENOSPC.
"""

import os
import shutil
import tempfile

from robot.api import logger

from . import scratch

MINIMUM_VARIABLE = "STEP_E2E_SUITE_MIN_FREE_MB"
REPORT_VARIABLE = "STEP_E2E_TMP_REPORT"
MIB = 1024 * 1024


class LaneGuard:
    ROBOT_LISTENER_API_VERSION = 3

    def __init__(self, minimum_mb=None):
        self.minimum = int(minimum_mb or os.environ.get(MINIMUM_VARIABLE) or 0) * MIB
        self.root = scratch.run_root()
        if scratch.dedicated_root():
            tempfile.tempdir = str(self.root)

    def low_space(self):
        free = shutil.disk_usage(self.root).free
        if free >= self.minimum:
            return None
        return (f"Only {free // MIB} MiB free under the run root {self.root} "
                f"(minimum {self.minimum // MIB} MiB); the temporary root holds "
                f"{scratch.usage(self.root) // MIB} MiB. Stopping the lane here.")  # fmt: skip

    def start_suite(self, data, result):
        if not data.tests:
            return
        message = self.low_space()
        if message:
            logger.error(message)
            data.setup.config(name="BuiltIn.Fatal Error", args=(message,))

    def end_suite(self, data, result):
        if data.tests and os.environ.get(REPORT_VARIABLE) == "suite":
            logger.console(f"Temporary root after {data.name}: {scratch.usage(self.root) // MIB} MiB")

    def close(self):
        logger.console(f"Temporary root at lane end: {scratch.usage(self.root) // MIB} MiB")
        scratch.remove(scratch.dedicated_root())
