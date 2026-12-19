// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {test} from "node:test"
import {coverageByTest, evidenceTargets, flakyTests, rowLevels, slowestSteps, slowestTests, sparkline, testFinder,
    testHistory} from "./insights.mjs"

const make = (id, durationMs, steps = [], extra = {}) => ({id, name: id, suite: "S", tags: [], status: "passed", durationMs, steps, ...extra})

test("the slowest tests and story steps come first, untimed ones never", () => {
    const tests = [make("a", 10, [{title: "Given x", durationMs: 9}]), make("b", 500, [{title: "When y", durationMs: 450},
        {title: "Then z"}]), make("c", undefined), make("d", 70, [{title: "Then w", durationMs: 60}])]
    assert.deepEqual(slowestTests(tests, 2).map(item => item.id), ["b", "d"])
    assert.deepEqual(slowestSteps(tests).map(item => [item.test.id, item.step.title]), [["b", "When y"], ["d", "Then w"], ["a", "Given x"]])
})

test("a sparkline spans its box, keeps gaps and puts the largest value on top", () => {
    const points = sparkline([1, null, 3, 2], 100, 20, 2)
    assert.deepEqual(points.map(point => point.index), [0, 2, 3])
    assert.equal(points[0].x, 2)
    assert.equal(points[2].x, 98)
    assert.equal(points[1].y, 2)
    assert.equal(points[0].y, 18)
    assert.deepEqual(sparkline([5, 5], 100, 20).map(point => point.y), [10, 10])
    assert.deepEqual(sparkline([null, NaN], 100, 20), [])
    assert.equal(sparkline([7], 100, 20)[0].x, 50)
})

test("a test's history gives its pass rate, durations and the commits it was flaky on", () => {
    const history = {
        runs: [{runId: "1", commit: "aaaaaaa", date: "2026-12-01T02:17:00Z"}, {runId: "2", commit: "aaaaaaa", date: "2026-12-02T02:17:00Z"},
            {runId: "3", commit: "bbbbbbb", date: "2026-12-03T02:17:00Z"}, {runId: "4", commit: "bbbbbbb", date: "2026-12-04T02:17:00Z"}],
        tests: {
            flaky: [[0, "passed", 100], [1, "failed", 900], [2, "passed", 110], [3, "skipped", null]],
            steady: [[2, "failed", 50], [3, "failed", 52]],
            broken: [[9, "passed", 1]],
        },
    }
    const flaky = testHistory(history, "flaky")
    assert.deepEqual([flaky.passed, flaky.failed, flaky.passRate, flaky.durations, flaky.flakyCommits],
        [2, 1, 2 / 3, [100, 900, 110, null], ["aaaaaaa"]])
    assert.deepEqual(testHistory(history, "steady").flakyCommits, [])
    assert.equal(testHistory(history, "steady").passRate, 0)
    assert.equal(testHistory(history, "broken").entries.length, 0)
    assert.equal(testHistory(history, "absent").passRate, null)
    assert.deepEqual(flakyTests(history), ["flaky"])
    assert.deepEqual(flakyTests(undefined), [])
})

test("a failed step points at the evidence it is about, its own words first", () => {
    const test_ = {name: "Ballots in two areas", views: [{kind: "admin-event", label: "Event"}, {kind: "voter-ballot", label: "Ballot"},
        {kind: "admin-tally", label: "Tally"}], files: [{kind: "tally-export", label: "Tally export", href: "downloads/0/s1-t1/tally.zip"},
        {kind: "electoral-log", label: "Log", href: "downloads/0/s1-t1/log.csv"}]}
    const path = [{title: "When the voters cast"}, {title: "Then Alice has 4 votes in the tally"}]
    const targets = evidenceTargets(test_, path)
    assert.deepEqual(targets.map(item => item.type === "view" ? "view:" + item.index : "file:" + item.href),
        ["view:3", "file:downloads/0/s1-t1/tally.zip", "view:2", "view:1"])
    assert.deepEqual(evidenceTargets({name: "x", views: [], files: []}, path), [])
    assert.deepEqual(evidenceTargets({name: "Something else"}, [{title: "Should Be Equal"}]), [])
})

test("coverage cases find their tests by name and suite file, and each row's levels list their cases", () => {
    const tests = [make("Stack.A", 1, [], {name: "A", source: "x/one.robot"}), make("Stack.A2", 1, [], {name: "A", source: "x/two.robot"}),
        make("Core.B", 1, [], {name: "B"})]
    const find = testFinder(tests)
    assert.equal(find("A", "x/two.robot").id, "Stack.A2")
    assert.equal(find("A", "x/none.robot").id, "Stack.A")
    assert.equal(find("missing"), undefined)
    const row = {scope: "contest.presentation", field: "blank_vote_policy", state: "covered", values: {allowed: "covered", warn: "open"},
        value_credits: {allowed: {behaviour: "observed"}},
        cases: [{case: "A", suite: "x/two.robot", value: "allowed", credit: "behaviour"}, {case: "B", value: "warn"},
            {case: "Gone", value: "allowed"}, {case: "B", value: "refused-value"}]}
    const levels = rowLevels(row)
    assert.deepEqual(levels.map(level => [level.value, level.cases.length]), [["allowed", 2], ["warn", 1], [null, 1]])
    assert.deepEqual(levels[0].credits, {behaviour: "observed"})
    const entries = coverageByTest({rows: [row]}, find)
    assert.deepEqual(entries.get("Stack.A2"), [{field: "contest.presentation.blank_vote_policy", value: "allowed", credit: "behaviour",
        verdict: undefined}])
    assert.equal(entries.get("Core.B").length, 2)
    assert.equal(coverageByTest(undefined, find).size, 0)
})
