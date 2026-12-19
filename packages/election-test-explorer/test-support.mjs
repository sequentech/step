// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// What the Explorer's tests need from the host. Locally a test whose tool is missing is
// skipped; under CI (GitHub sets CI=true) it runs and fails, since the workflow provides every
// tool and a skip there would hide that the test never ran.

import {strict as assert} from "node:assert"
import {execFileSync} from "node:child_process"

/** Whether every one of `tools` runs here (`TOOL -v`). */
export function hasTools(...tools) {
    try {
        for (const tool of tools) execFileSync(tool, ["-v"], {stdio: "ignore"})
        return true
    } catch {
        return false
    }
}

/** The `skip` option of a test that needs `what`: false when it is `available` or required
 * (STEP_E2E_REQUIRE_TOOLS=1, set by the robot-election workflow, which provides every tool). */
export function needs(available, what, env = process.env) {
    return !available && env.STEP_E2E_REQUIRE_TOOLS !== "1" && "needs " + what
}

/** Fails the test that runs without `what` (when STEP_E2E_REQUIRE_TOOLS=1). */
export function requireTool(available, what) {
    assert.ok(available, "needs " + what + ", which STEP_E2E_REQUIRE_TOOLS=1 requires")
}
