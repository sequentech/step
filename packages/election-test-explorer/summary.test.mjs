// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {test} from "node:test"
import {codeSpan, summarize} from "./summary.mjs"

const counts = (passed, failed) => ({passed, failed, skipped: 0, "not-run": 0})
const failure = {
    id: "Stack lane.Tally.T", run: 0, suite: "Stack lane.Tally", name: "Alice wins", status: "failed",
    source: "scripts/e2e/robot/battery/tally/sheets_stack.robot", line: 12, tags: [],
    message: "Expected 4 votes but got 3",
    steps: [{title: "When the tally runs", status: "passed"},
        {title: "Then Alice has 4 votes", status: "failed", steps: [{title: "Should Be Equal", status: "failed"}]}],
}

test("lists every lane and points at the failed step of each failed test", () => {
    const markdown = summarize({
        runs: [{name: "Stack lane", complete: true, status: "failed", counts: counts(5, 1)},
            {name: "Core lane", complete: false, status: "running", counts: counts(3, 0)}],
        tests: [failure],
    })
    assert.match(markdown, /\| Stack lane \| Failed \| 5 \| 1 \| 0 \| 0 \|/)
    assert.match(markdown, /\| Core lane \| Incomplete \| 3 \| 0 \| 0 \| 0 \|/)
    assert.match(markdown, /1 failed test/)
    assert.match(markdown, /Then Alice has 4 votes → Should Be Equal/)
    assert.match(markdown, /Expected 4 votes but got 3/)
})

test("keeps links, mentions, HTML and table delimiters from becoming Markdown", () => {
    const markdown = summarize({
        runs: [{name: "Lane | x", complete: true, status: "failed", counts: counts(0, 1)}],
        tests: [{...failure, name: "[link](https://x) <b>@someone</b> | pipe", message: "`code`"}],
    })
    assert.doesNotMatch(markdown, /\[link\]\(|<b>|@someone|`code`|Lane \| x/)
})

test("stays under the run page limit without losing the totals", () => {
    const tests = Array.from({length: 5000}, (_, i) => ({...failure, id: "t" + i, message: "x".repeat(600)}))
    const markdown = summarize({runs: [{name: "Stack lane", complete: true, status: "failed", counts: counts(0, 5000)}], tests})
    assert.ok(Buffer.byteLength(markdown) <= 500 * 1024 + 200)
    assert.match(markdown, /\| Stack lane \| Failed \| 0 \| 5000 \|/)
    assert.match(markdown, /Showing \d+ of 5000 failed tests/)
})

test("an empty or green run says so", () => {
    assert.match(summarize({runs: [], tests: []}), /No test recorded a result/)
    assert.match(summarize({runs: [{name: "Core lane", complete: true, status: "passed", counts: counts(1, 0)}],
        tests: [{...failure, status: "passed"}]}), /No test failed/)
})

test("a failed test says what its message usually means and what was captured", () => {
    const markdown = summarize({
        runs: [{name: "Browser lane", complete: true, status: "failed", counts: counts(0, 1)}],
        tests: [{...failure, message: "The candidate form shows '' for external_id, not 'ext-1'",
            files: [{label: "Election event export"}], views: [{label: "Event in the admin portal"}]}],
    })
    assert.match(markdown, /\*\*Expected:\*\* ext&#45;1 · \*\*Actual:\*\* \(empty\)/)
    assert.match(markdown, /\*\*What it usually means:\*\* An admin form shows another value than the one written\./)
    assert.match(markdown, /\*\*Where to look next:\*\* Rerun the test alone/)
    assert.match(markdown, /\*\*Evidence in the Explorer:\*\* Election event export, Event in the admin portal/)
    // The message of the failed step stands in when the test has none.
    const quiet = summarize({runs: [], tests: [{...failure, message: undefined,
        steps: [{title: "Then", status: "failed", message: "Test timeout 10 minutes exceeded."}]}]})
    assert.match(quiet, /The test or a keyword ran out of time/)
})

test("a failed test's replay command is offered as a code span, per product", () => {
    const run = product => ({name: "Stack lane", complete: true, status: "failed", counts: counts(0, 1),
        metadata: {Product: product, Lane: "stack", Paths: "tally", "Background seed": "9"}})
    const ovcs = summarize({runs: [run("ovcs")], tests: [failure]})
    assert.match(ovcs, /- \*\*Replay locally:\*\* `` scripts\/e2e\/run-battery\.sh --lanes stack --paths tally --test 'Alice wins' --seed 9 ``/)
    const release = summarize({runs: [run("release-10.1")], tests: [failure]})
    assert.match(release, /`` scripts\/e2e\/run\.sh --suite robot --lanes stack --paths tally --test 'Alice wins' --seed 9 ``/)
    // A run that does not name its product offers none; a name a code span cannot hold neither.
    assert.doesNotMatch(summarize({runs: [{...run("ovcs"), metadata: {}, name: "Odd"}], tests: [failure]}), /Replay/)
    assert.doesNotMatch(summarize({runs: [run("ovcs")], tests: [{...failure, name: "a `b` c"}]}), /Replay/)
    assert.equal(codeSpan("x\ny"), null)
})
