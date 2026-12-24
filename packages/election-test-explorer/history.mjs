// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The compact history of full battery runs the workflow keeps in the Actions cache: per
// run its id, attempt, commit and date, per test its status and duration. Test ids are
// stored once. Each attempt of a run is kept: a re-run that passes where the first attempt
// failed is what shows a test flaky.
//
//   {"version": 1, "tests": [id, ...],
//    "runs": [{"runId", "attempt", "commit", "date", "results": [[test index, status code, durationMs], ...]}]}
//
// A run without an attempt (recorded before attempts were) is attempt 1.
//
// Status codes: p passed, f failed, s skipped, n not run.

export const HISTORY_VERSION = 1
export const DEFAULT_KEEP = 30
const MAX_RUNS = 200
const MAX_TESTS = 50000
const CODES = {passed: "p", failed: "f", skipped: "s", "not-run": "n"}
const STATUSES = Object.fromEntries(Object.entries(CODES).map(([status, code]) => [code, status]))
const RUN_ID = /^[1-9]\d{0,18}$/
const MAX_ATTEMPT = 1000
const COMMIT = /^[0-9a-f]{7,40}$/
const DATE = /^\d{4}-\d\d-\d\dT\d\d:\d\d(:\d\d(\.\d{1,9})?)?(Z|[+-]\d\d:\d\d)?$/

function check(ok, problem) {
    if (!ok) throw new Error("Invalid Explorer history: " + problem)
}

export function emptyHistory() {
    return {version: HISTORY_VERSION, tests: [], runs: []}
}

/** A history file's data, checked field by field; anything unknown is dropped. */
export function readHistory(data) {
    check(data && typeof data === "object" && data.version === HISTORY_VERSION, "not version 1")
    check(Array.isArray(data.tests) && data.tests.length <= MAX_TESTS, "tests is not a list")
    const tests = data.tests.map(id => {
        check(typeof id === "string" && id.trim() && id.length <= 8000, "a test id is not a text")
        return id
    })
    check(new Set(tests).size === tests.length, "a test id is listed twice")
    check(Array.isArray(data.runs) && data.runs.length <= MAX_RUNS, "runs is not a list")
    const runs = data.runs.map(run => {
        check(run && typeof run === "object", "a run is not an object")
        check(RUN_ID.test(run.runId) && (run.commit === "" || COMMIT.test(run.commit)) && DATE.test(run.date),
            "a run has no valid id, commit and date")
        const attempt = run.attempt ?? 1
        check(validAttempt(attempt), "a run's attempt is not a whole number from 1 to " + MAX_ATTEMPT)
        check(Array.isArray(run.results) && run.results.length <= MAX_TESTS, "a run's results are not a list")
        return {runId: run.runId, attempt, commit: run.commit, date: run.date, results: run.results.map(result => {
            check(Array.isArray(result) && result.length === 3, "a result is not [test, status, duration]")
            const [test, code, durationMs] = result
            check(Number.isSafeInteger(test) && test >= 0 && test < tests.length, "a result names no test")
            check(Object.hasOwn(STATUSES, code), "a result has an unknown status")
            check(durationMs === null || (Number.isSafeInteger(durationMs) && durationMs >= 0), "a duration is not whole milliseconds")
            return [test, code, durationMs]
        })}
    })
    check(new Set(runs.map(key)).size === runs.length, "a run's attempt is listed twice")
    return {version: HISTORY_VERSION, tests, runs}
}

function validAttempt(attempt) {
    return Number.isSafeInteger(attempt) && attempt >= 1 && attempt <= MAX_ATTEMPT
}

const key = run => run.runId + "-" + run.attempt

// Oldest first: by time (dates in different offsets compare as instants), then run and attempt.
function chronological(a, b) {
    return Date.parse(a.date) - Date.parse(b.date) || a.runId.length - b.runId.length ||
        (a.runId < b.runId ? -1 : a.runId > b.runId ? 1 : 0) || a.attempt - b.attempt
}

/**
 * The history with `report`'s tests added as attempt `attempt` of run `runId` at `commit`
 * and `date`, keeping the newest `keep` runs. Another attempt of the same run is kept beside
 * it; only the same attempt recorded again replaces its entry.
 */
export function mergeRun(history, report, {runId, attempt = 1, commit, date, keep = DEFAULT_KEEP}) {
    check(RUN_ID.test(runId), "the run id is not a number")
    check(validAttempt(attempt), "the attempt is not a whole number from 1 to " + MAX_ATTEMPT)
    check(commit === "" || COMMIT.test(commit), "the commit is not a hexadecimal hash")
    check(DATE.test(date), "the date is not an ISO 8601 time")
    check(Number.isSafeInteger(keep) && keep > 0 && keep <= MAX_RUNS, "keep is not between 1 and " + MAX_RUNS)
    const runs = history.runs.filter(run => key(run) !== key({runId, attempt}))
    const ids = new Map(history.tests.map((id, index) => [id, index]))
    const tests = [...history.tests]
    const results = report.tests.map(test => {
        if (!ids.has(test.id)) {
            ids.set(test.id, tests.length)
            tests.push(test.id)
        }
        return [ids.get(test.id), CODES[test.status], Number.isFinite(test.durationMs) ? Math.round(test.durationMs) : null]
    })
    runs.push({runId, attempt, commit, date, results})
    runs.sort(chronological)
    return compact({version: HISTORY_VERSION, tests, runs: runs.slice(-keep)})
}

// Drop the ids no kept run mentions and renumber the rest.
function compact(history) {
    const used = [...new Set(history.runs.flatMap(run => run.results.map(([test]) => test)))].sort((a, b) => a - b)
    const index = new Map(used.map((old, at) => [old, at]))
    return {version: HISTORY_VERSION, tests: used.map(old => history.tests[old]),
        runs: history.runs.map(run => ({...run, results: run.results.map(([test, code, ms]) => [index.get(test), code, ms])}))}
}

/**
 * What the page needs for the report's tests: `{runs: [{runId, attempt, commit, date}],
 * tests: {id: [[run index, status, durationMs]]}}`, oldest run first.
 */
export function pageHistory(history, testIds) {
    const wanted = new Set(testIds)
    const tests = {}
    history.runs.forEach((run, index) => {
        for (const [test, code, durationMs] of run.results) {
            const id = history.tests[test]
            if (!wanted.has(id)) continue
            ;(tests[id] ||= []).push([index, STATUSES[code], durationMs])
        }
    })
    return {runs: history.runs.map(({runId, attempt, commit, date}) => ({runId, attempt, commit, date})), tests}
}

/** A history file's data from the page's (`pageHistory`), for a saved report read back. */
export function historyFromPage(page) {
    check(page && typeof page === "object" && Array.isArray(page.runs) && page.runs.length <= MAX_RUNS, "no runs")
    check(page.tests && typeof page.tests === "object" && !Array.isArray(page.tests), "no tests")
    const tests = Object.keys(page.tests).slice(0, MAX_TESTS)
    const runs = page.runs.map(run => ({runId: run?.runId, attempt: run?.attempt, commit: run?.commit, date: run?.date, results: []}))
    tests.forEach((id, index) => {
        check(Array.isArray(page.tests[id]), "a test's record is not a list")
        for (const entry of page.tests[id]) {
            check(Array.isArray(entry) && Number.isSafeInteger(entry[0]) && runs[entry[0]], "a record names no run")
            runs[entry[0]].results.push([index, CODES[entry[1]], entry[2]])
        }
    })
    return readHistory({version: HISTORY_VERSION, tests, runs})
}
