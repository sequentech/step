// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// What the page computes from the loaded runs: the slowest tests and steps, sparkline
// geometry, a test's history across recorded runs, and the evidence a failed step points
// at. Shared by the page (inlined as a classic script, so no imports) and the tests.

/** The `limit` slowest tests with a duration, slowest first. */
export function slowestTests(tests, limit = 10) {
    return tests.filter(test => Number.isFinite(test.durationMs))
        .sort((a, b) => b.durationMs - a.durationMs || a.id.localeCompare(b.id)).slice(0, limit)
}

/** The `limit` slowest story steps (a test's own Given/When/Then lines): `[{test, step, durationMs}]`. */
export function slowestSteps(tests, limit = 10) {
    const steps = []
    for (const test of tests) {
        for (const step of test.steps) {
            if (Number.isFinite(step.durationMs)) steps.push({test, step, durationMs: step.durationMs})
        }
    }
    return steps.sort((a, b) => b.durationMs - a.durationMs || a.test.id.localeCompare(b.test.id)).slice(0, limit)
}

/**
 * Sparkline points for `values` (numbers or null for a gap) in a `width` × `height` box:
 * `[{x, y, value, index}]`, the largest value at the top. A flat series sits in the middle.
 */
export function sparkline(values, width, height, pad = 2) {
    const known = values.filter(Number.isFinite)
    if (!known.length) return []
    const low = Math.min(...known), high = Math.max(...known)
    const step = values.length > 1 ? (width - 2 * pad) / (values.length - 1) : 0
    const points = []
    values.forEach((value, index) => {
        if (!Number.isFinite(value)) return
        const y = high === low ? height / 2 : pad + (high - value) / (high - low) * (height - 2 * pad)
        points.push({x: values.length > 1 ? pad + index * step : width / 2, y, value, index})
    })
    return points
}

/**
 * A test's record across the recorded runs, oldest first: `history.tests[id]` is
 * `[[run index, status, durationMs]]` and `history.runs[i]` is `{runId, attempt, commit, date}`.
 * Returns `{entries, passed, failed, passRate, durations, flakyCommits}`; the pass rate
 * counts passed and failed runs only. A commit with both a pass and a failure, in two runs
 * or two attempts of one run, is flaky.
 */
export function testHistory(history, id) {
    const rows = history?.tests?.[id] || []
    const entries = rows.map(([run, status, durationMs]) => ({run: history.runs[run], status, durationMs}))
        .filter(entry => entry.run)
    const passed = entries.filter(entry => entry.status === "passed").length
    const failed = entries.filter(entry => entry.status === "failed").length
    const byCommit = new Map()
    for (const entry of entries) {
        if (!entry.run.commit || !["passed", "failed"].includes(entry.status)) continue
        if (!byCommit.has(entry.run.commit)) byCommit.set(entry.run.commit, new Set())
        byCommit.get(entry.run.commit).add(entry.status)
    }
    return {
        entries,
        passed,
        failed,
        passRate: passed + failed ? passed / (passed + failed) : null,
        durations: entries.map(entry => Number.isFinite(entry.durationMs) ? entry.durationMs : null),
        flakyCommits: [...byCommit].filter(([, seen]) => seen.size === 2).map(([commit]) => commit),
    }
}

/** Every test id the history marks flaky: passed and failed on one commit. */
export function flakyTests(history) {
    return Object.keys(history?.tests || {}).filter(id => testHistory(history, id).flakyCommits.length)
}

// What a failed step is about, from its words, and the evidence that shows it, in order.
const TOPICS = [
    [/\b(tally|tallied|result|results|winner|winners|count|counted|votes for|totals?)\b/i,
        [["view", "admin-tally"], ["file", "tally-export"], ["file", "report"]]],
    [/\b(ballot|ballots|vote|voter|voters|cast|portal|screen|selection|review)\b/i,
        [["view", "voter-ballot"], ["view", "admin-event"], ["file", "event-export"]]],
    [/\b(event|election|elections|contest|contests|candidate|candidates|area|areas|import|imported|publish|published|setting|settings)\b/i,
        [["view", "admin-event"], ["file", "event-export"]]],
    [/\b(log|logs|logged|electoral log|audit)\b/i, [["file", "electoral-log"], ["file", "event-log"], ["file", "service-log"]]],
]

/**
 * The evidence a failure points at, best first: `[{type: "view", index, label} |
 * {type: "file", href, label}]`, where a view's index is its tab (the story is tab 0).
 * The failed step's own words decide first, then its callers'; nothing matches without evidence.
 */
export function evidenceTargets(test, path) {
    const views = test.views || [], files = test.files || []
    const out = [], seen = new Set()
    const add = (type, kind) => {
        if (type === "view") {
            const index = views.findIndex(view => view.kind === kind)
            if (index >= 0 && !seen.has("v" + index)) {
                seen.add("v" + index)
                out.push({type, index: index + 1, label: views[index].label, kind})
            }
        } else {
            for (const file of files.filter(file => file.kind === kind)) {
                if (seen.has(file.href)) continue
                seen.add(file.href)
                out.push({type, href: file.href, label: file.label, kind})
            }
        }
    }
    const texts = [...path].reverse().map(step => [step.title, ...(step.args || []), step.message || ""].join(" "))
    texts.push(test.name, test.message || "")
    for (const text of texts) {
        for (const [pattern, targets] of TOPICS) {
            if (pattern.test(text)) for (const [type, kind] of targets) add(type, kind)
        }
    }
    return out
}

/**
 * A finder of the loaded tests other reports name by test name (coverage rows, families,
 * enum variants): `find(name, source)` gives the test of that name, from that suite file
 * when the report says which, or undefined.
 */
export function testFinder(tests) {
    const byName = new Map()
    for (const test of tests) {
        if (!byName.has(test.name)) byName.set(test.name, [])
        byName.get(test.name).push(test)
    }
    return (name, source) => {
        const found = byName.get(name) || []
        return (source && found.find(test => test.source === source)) || found[0]
    }
}

/** Each test's coverage entries from row states: `Map(test id → [{field, value, credit, verdict}])`. */
export function coverageByTest(rowStates, find) {
    const out = new Map()
    for (const row of rowStates?.rows || []) {
        for (const entry of row.cases) {
            const test = find(entry.case, entry.suite)
            if (!test) continue
            if (!out.has(test.id)) out.set(test.id, [])
            const list = out.get(test.id)
            if (list.length < 200) {
                list.push({field: row.scope + "." + row.field, value: entry.value || "", credit: entry.credit, verdict: entry.verdict})
            }
        }
    }
    return out
}

/**
 * A coverage row's levels with their cases: `[{value, state, credits, cases}]`, then the
 * cases of no listed level (a refusal, an absent value) as a level of their own.
 */
export function rowLevels(row) {
    const levels = Object.entries(row.values).map(([value, state]) => ({value, state, credits: row.value_credits[value], cases: []}))
    const other = {value: null, state: null, cases: []}
    for (const entry of row.cases) {
        const level = levels.find(item => item.value === (entry.value ?? ""))
        ;(level || other).cases.push(entry)
    }
    return other.cases.length ? [...levels, other] : levels
}
