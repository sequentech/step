// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {test} from "node:test"
import {emptyHistory, historyFromPage, mergeRun, pageHistory, readHistory} from "./history.mjs"
import {testHistory} from "./insights.mjs"

const commit = "0123456789abcdef0123456789abcdef01234567"
const report = (...tests) => ({tests: tests.map(([id, status, durationMs]) => ({id, status, durationMs}))})
const at = day => "2026-12-" + String(day).padStart(2, "0") + "T02:17:00Z"

test("runs are added oldest first, ids stored once, and only the newest kept", () => {
    let history = emptyHistory()
    for (let day = 1; day <= 5; day++) {
        history = mergeRun(history, report(["Lane.A", day === 3 ? "failed" : "passed", 1000 + day], ["Lane.B", "passed", 10.6]),
            {runId: String(100 + day), commit, date: at(day), keep: 3})
    }
    assert.deepEqual(history.runs.map(run => run.runId), ["103", "104", "105"])
    assert.deepEqual(history.tests, ["Lane.A", "Lane.B"])
    assert.deepEqual(history.runs[0].results, [[0, "f", 1003], [1, "p", 11]])
    // The same attempt recorded again replaces its run; a run on another date is placed by date.
    history = mergeRun(history, report(["Lane.C", "skipped", undefined]), {runId: "104", commit, date: at(4), keep: 3})
    history = mergeRun(history, report(["Lane.A", "passed", 1]), {runId: "99", commit: "", date: at(2), keep: 5})
    assert.deepEqual(history.runs.map(run => run.runId), ["99", "103", "104", "105"])
    assert.deepEqual(history.tests, ["Lane.A", "Lane.B", "Lane.C"])
    assert.deepEqual(history.runs[2].results, [[2, "s", null]])
    assert.deepEqual(readHistory(JSON.parse(JSON.stringify(history))), history)
})

test("tests no kept run mentions leave the history", () => {
    let history = mergeRun(emptyHistory(), report(["Old", "passed", 1]), {runId: "1", commit, date: at(1)})
    history = mergeRun(history, report(["New", "passed", 1]), {runId: "2", commit, date: at(2), keep: 1})
    assert.deepEqual(history.tests, ["New"])
    assert.deepEqual(history.runs[0].results, [[0, "p", 1]])
})

test("the page gets the report's tests only, and a test passed and failed on one commit is flaky", () => {
    let history = mergeRun(emptyHistory(), report(["A", "passed", 5], ["Other", "passed", 1]), {runId: "1", commit, date: at(1)})
    history = mergeRun(history, report(["A", "failed", 7]), {runId: "2", commit, date: at(2)})
    const page = pageHistory(history, ["A"])
    assert.deepEqual(page, {runs: [{runId: "1", attempt: 1, commit, date: at(1)}, {runId: "2", attempt: 1, commit, date: at(2)}],
        tests: {A: [[0, "passed", 5], [1, "failed", 7]]}})
    assert.deepEqual(testHistory(page, "A").flakyCommits, [commit])
    // A saved report's history reads back as the same history.
    assert.deepEqual(pageHistory(historyFromPage(page), ["A"]), page)
})

test("a history file of the wrong shape is refused field by field", () => {
    const good = mergeRun(emptyHistory(), report(["A", "passed", 5]), {runId: "1", commit, date: at(1)})
    const variants = [
        {...good, version: 2},
        {...good, tests: "A"},
        {...good, tests: ["A", "A"]},
        {...good, tests: [{id: "A"}]},
        {...good, runs: [{...good.runs[0], runId: "javascript:alert(1)"}]},
        {...good, runs: [{...good.runs[0], commit: "<script>"}]},
        {...good, runs: [{...good.runs[0], date: "yesterday"}]},
        {...good, runs: [{...good.runs[0], results: [[5, "p", 1]]}]},
        {...good, runs: [{...good.runs[0], results: [[0, "passed", 1]]}]},
        {...good, runs: [{...good.runs[0], results: [[0, "p", -1]]}]},
        {...good, runs: [{...good.runs[0], results: [[0, "p", 1e300]]}]},
        {...good, runs: [{...good.runs[0], results: [[0, "p", 1, "extra"]]}]},
        {...good, runs: Array.from({length: 201}, () => good.runs[0])},
        {...good, runs: [{...good.runs[0], attempt: 0}]},
        {...good, runs: [{...good.runs[0], attempt: "2"}]},
        {...good, runs: [good.runs[0], {...good.runs[0]}]},
    ]
    for (const data of variants) assert.throws(() => readHistory(data), /Invalid Explorer history/, JSON.stringify(data).slice(0, 80))
    assert.throws(() => mergeRun(good, report(), {runId: "x", commit, date: at(1)}), /run id/)
    assert.throws(() => mergeRun(good, report(), {runId: "1", commit: "HEAD", date: at(1)}), /commit/)
    assert.throws(() => mergeRun(good, report(), {runId: "1", commit, date: at(1), keep: 0}), /keep/)
    assert.throws(() => mergeRun(good, report(), {runId: "1", attempt: 1.5, commit, date: at(1)}), /attempt/)
    assert.throws(() => historyFromPage({runs: [{}], tests: {A: [[3, "passed", 1]]}}), /names no run/)
    // Unknown fields are dropped.
    assert.deepEqual(Object.keys(readHistory({...good, secret: 1, runs: [{...good.runs[0], token: "x"}]}).runs[0]),
        ["runId", "attempt", "commit", "date", "results"])
})

test("a re-run's attempt is kept beside the first, so failed then passed on a re-run is flaky", () => {
    let history = mergeRun(emptyHistory(), report(["A", "failed", 5]), {runId: "7", commit, date: at(1)})
    history = mergeRun(history, report(["A", "passed", 4]), {runId: "7", attempt: 2, commit, date: at(1).replace("02:17", "03:40")})
    assert.deepEqual(history.runs.map(run => [run.runId, run.attempt]), [["7", 1], ["7", 2]])
    const page = pageHistory(readHistory(JSON.parse(JSON.stringify(history))), ["A"])
    assert.deepEqual(testHistory(page, "A").flakyCommits, [commit])
    assert.deepEqual(pageHistory(historyFromPage(page), ["A"]), page)
    // A run recorded before attempts were reads as attempt 1, and its re-run joins it.
    const older = {version: 1, tests: ["A"], runs: [{runId: "8", commit, date: at(2), results: [[0, "f", 1]]}]}
    const merged = mergeRun(readHistory(older), report(["A", "passed", 1]), {runId: "8", attempt: 2, commit, date: at(2)})
    assert.deepEqual(merged.runs.map(run => [run.runId, run.attempt]), [["8", 1], ["8", 2]])
})

test("runs are ordered by the time they ran, whatever the offset or precision their dates are written in", () => {
    let history = mergeRun(emptyHistory(), report(["A", "passed", 1]), {runId: "1", commit, date: "2026-12-01T10:00:00+02:00"})
    history = mergeRun(history, report(["A", "passed", 1]), {runId: "2", commit, date: "2026-12-01T09:00:00Z"})
    history = mergeRun(history, report(["A", "passed", 1]), {runId: "3", commit, date: "2026-12-01T08:30:00.5Z"})
    // 10:00+02:00 is 08:00Z: the oldest, although its text sorts last.
    assert.deepEqual(history.runs.map(run => run.runId), ["1", "3", "2"])
    // Run ids order numerically when the times are the same.
    history = mergeRun(emptyHistory(), report(["A", "passed", 1]), {runId: "10", commit, date: at(1)})
    history = mergeRun(history, report(["A", "passed", 1]), {runId: "9", commit, date: at(1)})
    assert.deepEqual(history.runs.map(run => run.runId), ["9", "10"])
})
