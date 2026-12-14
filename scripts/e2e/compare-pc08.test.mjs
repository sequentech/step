// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {test} from "node:test"
import {exactPassingReport} from "../../packages/election-test-explorer/compare-pc08.mjs"

const sha = "a".repeat(40)
const id = "pc08-native-browser"
const image = "pc08-native-ballot.png"
const good = {caseId: id, sha, status: "passed", steps: [{status: "passed"}], preview: {path: "./downloads/" + image}}
const render = (...rows) => '<script type="application/json" id="data">' + JSON.stringify(rows) + '</script>'
const check = html => exactPassingReport(html, id, sha, image)

test("only exact-build, passing PC-08 evidence with its prescribed capture is comparable", () => {
    assert.equal(check(render(good)), true)
    for (const fields of [
        {sha: "b".repeat(40)}, {caseId: "other"}, {status: "running"}, {steps: []},
        {steps: [{status: "failed"}]}, {preview: null}, {preview: {path: "./downloads/ballot-screen.png"}},
    ]) {
        assert.equal(check(render({...good, ...fields})), false)
    }
    assert.equal(check(render(good, good)), false)
    assert.equal(check(render(good) + render(good)), false)
    assert.equal(check("<script>doNotRun()</script>"), false)
    assert.equal(check("x".repeat(2 * 1024 * 1024 + 1)), false)
})
