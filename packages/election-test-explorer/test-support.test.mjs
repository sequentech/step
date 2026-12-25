// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {test} from "node:test"
import {hasTools, needs, requireTool} from "./test-support.mjs"

// Review round 5: the Actions reader's tests skipped without zip, under CI too. Review round 6:
// STEP_E2E_REQUIRE_TOOLS=1 decides, not CI=true.
test("a test whose tool is missing skips, and runs and fails when the tools are required", () => {
    assert.equal(needs(false, "zip and unzip", {CI: "true"}), "needs zip and unzip")
    assert.equal(needs(false, "zip and unzip", {}), "needs zip and unzip")
    assert.equal(needs(false, "zip and unzip", {STEP_E2E_REQUIRE_TOOLS: ""}), "needs zip and unzip")
    assert.equal(needs(false, "zip and unzip", {STEP_E2E_REQUIRE_TOOLS: "1"}), false)
    assert.equal(needs(true, "zip and unzip", {}), false)
    assert.throws(() => requireTool(false, "zip and unzip"), /needs zip and unzip, which STEP_E2E_REQUIRE_TOOLS=1 requires/)
    requireTool(true, "zip and unzip")
    assert.equal(hasTools("step-e2e-no-such-tool"), false)
    assert.equal(hasTools(), true)
})
