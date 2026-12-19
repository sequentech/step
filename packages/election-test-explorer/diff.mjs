// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Two runs compared test by test: status changes, tests only one of them has, and
// durations that changed by more than a share (20% by default). Rendered as a static page
// (no script, the Explorer's CSP) or as plain text.
//
// A test only one run has is new or removed only when the other run ran its part of the
// battery: its lane, over paths that hold its suite, and for a browser case outside the pr
// set, the browser cases outside it. Otherwise it was not run there (a CI shard, a --paths
// run or the pr browser set), which says nothing about the test. A run that records its lane
// records its paths too (none: the whole battery); for an older run, which records neither,
// the suite files its tests came from stand for its paths. A lane split into CI shards is
// whole only when the report holds every shard the run's plan gave it: the shards of a full
// run (Scope full) record the plan (Plan, "shard=lanes ...") and their own name (Shard), so a
// suite or directory the other run never listed is one its commit did not have. Without every
// planned shard (a shard's report is missing, or an older run that records no plan) the lane
// is the paths its shards list, and a suite file stands only for itself.

import {runLane} from "./replay.mjs"

export const DEFAULT_THRESHOLD = 0.2
// Below this, a duration change is noise: a test of 40 ms that takes 60 ms is not slower.
export const DEFAULT_MIN_MS = 1000
const STATUS_ORDER = ["failed", "not-run", "skipped", "passed"]
const NAMES = {passed: "Passed", failed: "Failed", skipped: "Skipped", "not-run": "Not run"}

const brief = test => ({id: test.id, name: test.name, suite: test.suite, status: test.status, durationMs: test.durationMs})
const BATTERY = "scripts/e2e/robot/battery/"
const ran = status => status === "passed" || status === "failed"

// Whether `run` holds only part of what it was to run: still live, or stopped by a signal.
const partial = run => run.complete === false || run.interrupted === true

// What `report` ran, per lane: `Map(lane → {whole, paths, allBrowser})`, `paths` the
// battery paths (or, for an older run, suite files) it ran. A report whose runs or a test's
// lane are unknown says nothing: null.
function scopes(report) {
    if (!Array.isArray(report.runs)) return null
    const lanes = new Map()
    for (const test of report.tests) {
        const run = report.runs[test.run]
        const lane = run && runLane(run, test)
        if (!lane) return null
        if (!lanes.has(lane)) lanes.set(lane, {paths: [], whole: false, allBrowser: false, finished: false})
        const scope = lanes.get(lane)
        // A run a signal stopped (the lane's watchdog) or still live ran only the cases it
        // holds: the cases it never reached were not run, not removed.
        if (partial(run)) continue
        scope.finished = true
        const paths = run.metadata?.Paths
        if (typeof paths === "string" && paths) scope.paths.push(...paths.split(","))
        else if (run.metadata?.Lane || typeof test.source !== "string" || !test.source.startsWith(BATTERY)) scope.whole = true
        else scope.paths.push(test.source.slice(BATTERY.length))
        if (!(test.tags || []).includes("pr")) scope.allBrowser = true
    }
    for (const [lane, scope] of lanes) if (everyPlannedShard(report.runs, lane)) scope.whole = true
    return lanes
}

// The shards of `lane` in a plan ("shard=lanes shard=lanes ..."), or null when it names none.
export function plannedShards(plan, lane) {
    if (typeof plan !== "string" || !plan) return null
    const shards = plan.split(" ").map(entry => entry.split("=")).filter(([shard, lanes]) =>
        shard && typeof lanes === "string" && lanes.split(",").includes(lane)).map(([shard]) => shard)
    return shards.length ? shards : null
}

// Whether `runs` hold every shard their full run's plan gave `lane`: its runs must all be
// shards of one full run with one plan. A shard is present only when its run finished whole:
// partial data (a live file, or a run a signal such as the lane's watchdog stopped) holds
// only the cases before the stop.
function everyPlannedShard(runs, lane) {
    const ofLane = runs.filter(run => run?.metadata?.Lane === lane)
    if (!ofLane.length || !ofLane.every(run => run.metadata.Scope === "full" && run.metadata.Plan && run.metadata.Shard)) return false
    const plans = new Set(ofLane.map(run => run.metadata.Plan))
    if (plans.size !== 1) return false
    const planned = plannedShards([...plans][0], lane)
    const present = new Set(ofLane.filter(run => !partial(run)).map(run => run.metadata.Shard))
    return !!planned && planned.every(shard => present.has(shard))
}

// Whether the run whose scopes are `other` ran the part of the battery `test` (of `report`) is in.
function inScope(other, report, test) {
    if (!other) return true
    const lane = runLane(report.runs?.[test.run], test)
    if (!lane) return true
    const scope = other.get(lane)
    if (!scope) return false
    if (lane === "browser" && !(test.tags || []).includes("pr") && !scope.allBrowser) return false
    // The plurality lane always runs whole, unless a signal stopped it (the watchdog, then its
    // hard kill): the cases it never reached were not run.
    if (lane === "plurality") return scope.whole || scope.finished
    if (scope.whole || typeof test.source !== "string" || !test.source.startsWith(BATTERY)) return true
    const suite = test.source.slice(BATTERY.length)
    return scope.paths.some(path => path === "" || suite === path || suite.startsWith(path.replace(/\/$/, "") + "/"))
}

/**
 * `{changed, added, removed, notRunBefore, notRunAfter, slower, faster, counts}` between run
 * `a` (before) and `b` (after), tests matched by id. A test only `b` has is added when `a` ran
 * its part of the battery, else in notRunBefore; one only `a` has is removed when `b` ran its
 * part, else in notRunAfter. A duration change counts when both runs timed the test, the
 * longer time is at least `minMs` and the change is more than `threshold` of the first; a test
 * that ran before in 0 ms or untimed is slower (change null) when it now takes `minMs` or more.
 */
export function diffReports(a, b, {threshold = DEFAULT_THRESHOLD, minMs = DEFAULT_MIN_MS} = {}) {
    const before = new Map(a.tests.map(test => [test.id, test]))
    const after = new Map(b.tests.map(test => [test.id, test]))
    const [scopeA, scopeB] = [scopes(a), scopes(b)]
    const changed = [], added = [], removed = [], notRunBefore = [], notRunAfter = [], slower = [], faster = []
    for (const [id, test] of after) {
        const old = before.get(id)
        if (!old) {
            ;(inScope(scopeA, b, test) ? added : notRunBefore).push(brief(test))
            continue
        }
        if (old.status !== test.status) changed.push({...brief(test), from: old.status, to: test.status})
        const [from, to] = [old.durationMs, test.durationMs]
        if (Number.isFinite(from) && Number.isFinite(to) && from > 0) {
            if (Math.max(from, to) >= minMs && Math.abs(to - from) / from > threshold) {
                ;(to > from ? slower : faster).push({...brief(test), from, to, change: (to - from) / from})
            }
        } else if (Number.isFinite(to) && to >= minMs && ran(old.status)) {
            slower.push({...brief(test), from: Number.isFinite(from) ? from : null, to, change: null})
        }
    }
    for (const [id, test] of before) if (!after.has(id)) (inScope(scopeB, a, test) ? removed : notRunAfter).push(brief(test))
    const rank = status => STATUS_ORDER.indexOf(status)
    const share = item => item.change ?? Infinity
    changed.sort((x, y) => rank(x.to) - rank(y.to) || x.id.localeCompare(y.id))
    slower.sort((x, y) => (share(x) === share(y) ? 0 : share(y) - share(x)) || x.id.localeCompare(y.id))
    faster.sort((x, y) => x.change - y.change || x.id.localeCompare(y.id))
    for (const list of [added, removed, notRunBefore, notRunAfter]) list.sort((x, y) => x.id.localeCompare(y.id))
    return {changed, added, removed, notRunBefore, notRunAfter, slower, faster,
        counts: {before: before.size, after: after.size}, threshold, minMs}
}

export function seconds(ms) {
    if (!Number.isFinite(ms)) return "untimed"
    return ms < 1000 ? ms + " ms" : (ms / 1000).toFixed(1) + " s"
}

const percent = share => share === null ? "new time" : (share > 0 ? "+" : "") + Math.round(share * 100) + "%"

/** The comparison as plain text, one line per finding. */
export function diffText(diff, labels) {
    const lines = ["Comparing " + labels[0] + " (" + diff.counts.before + " tests) with " + labels[1] + " (" + diff.counts.after + " tests)"]
    const block = (title, items, line) => {
        lines.push("", title + ": " + items.length)
        for (const item of items) lines.push("  " + line(item))
    }
    block("Status changes", diff.changed, item => NAMES[item.from] + " -> " + NAMES[item.to] + "  " + item.id)
    block("New tests", diff.added, item => NAMES[item.status] + "  " + item.id)
    block("Removed tests", diff.removed, item => NAMES[item.status] + "  " + item.id)
    block("Not run in " + labels[1] + " (outside the lanes, paths or browser set it ran)", diff.notRunAfter,
        item => NAMES[item.status] + "  " + item.id)
    block("Not run in " + labels[0] + " (outside the lanes, paths or browser set it ran)", diff.notRunBefore,
        item => NAMES[item.status] + "  " + item.id)
    const timed = item => percent(item.change) + " (" + seconds(item.from) + " -> " + seconds(item.to) + ")  " + item.id
    block("Slower by more than " + Math.round(diff.threshold * 100) + "%", diff.slower, timed)
    block("Faster by more than " + Math.round(diff.threshold * 100) + "%", diff.faster, timed)
    return lines.join("\n") + "\n"
}

function escape(text) {
    return String(text).replace(/[&<>"']/g, char => "&#" + char.charCodeAt(0) + ";")
}

const STYLE = `body{font:15px/1.5 system-ui,sans-serif;color:#172c44;background:#f3f6fa;margin:0}
header{background:#102a48;color:#fff;padding:18px 3%}main{width:min(94%,1200px);margin:24px auto}
section{background:#fff;border:1px solid #dce5ed;border-radius:14px;padding:18px;margin:0 0 16px}
h1{font-size:1.2rem;margin:0}h2{font-size:1.05rem;margin:0 0 8px}p{color:#52667a;margin:4px 0}
table{border-collapse:collapse;width:100%;font-size:.86rem}th,td{text-align:left;padding:5px 8px;border-bottom:1px solid #dce5ed;vertical-align:top}
th{font-size:.72rem;text-transform:uppercase;letter-spacing:.04em;color:#52667a}.passed{color:#00644a}.failed{color:#ae222a}
.skipped,.not-run{color:#77550d}td.num{font-variant-numeric:tabular-nums;white-space:nowrap}`

/** The comparison as a static page: no script, nothing fetched. */
export function diffPage(diff, labels) {
    const status = value => `<span class="${escape(value)}">${escape(NAMES[value] || value)}</span>`
    const table = (title, items, headings, cells) => `<section><h2>${escape(title)} (${items.length})</h2>` +
        (items.length ? `<table><thead><tr>${headings.map(name => `<th>${escape(name)}</th>`).join("")}</tr></thead><tbody>` +
            items.map(item => `<tr>${cells(item).join("")}</tr>`).join("") + "</tbody></table>" : "<p>None.</p>") + "</section>"
    const test = item => `<td>${escape(item.name)}<br><small>${escape(item.suite)}</small></td>`
    const timed = item => [test(item), `<td class="num">${escape(percent(item.change))}</td>`,
        `<td class="num">${escape(seconds(item.from))} → ${escape(seconds(item.to))}</td>`]
    const share = Math.round(diff.threshold * 100) + "%"
    return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>Election Test Explorer · comparison</title><style>${STYLE}</style></head><body>
<header><h1>Election Test Explorer · ${escape(labels[0])} → ${escape(labels[1])}</h1></header><main>
<section><p>${escape(labels[0])}: ${diff.counts.before} tests. ${escape(labels[1])}: ${diff.counts.after} tests.
Durations count when they changed by more than ${share} and one of them is at least ${escape(seconds(diff.minMs))};
a test that ran in 0 ms or untimed before counts when it now takes that long.
A test one run did not reach (another lane, other paths or the pr browser set) is listed as not run there, not as new or removed.</p></section>
${table("Status changes", diff.changed, ["Test", "Before", "After"], item => [test(item), `<td>${status(item.from)}</td>`, `<td>${status(item.to)}</td>`])}
${table("New tests", diff.added, ["Test", "Status"], item => [test(item), `<td>${status(item.status)}</td>`])}
${table("Removed tests", diff.removed, ["Test", "Status before"], item => [test(item), `<td>${status(item.status)}</td>`])}
${table("Not run in " + labels[1], diff.notRunAfter, ["Test", "Status before"], item => [test(item), `<td>${status(item.status)}</td>`])}
${table("Not run in " + labels[0], diff.notRunBefore, ["Test", "Status after"], item => [test(item), `<td>${status(item.status)}</td>`])}
${table("Slower by more than " + share, diff.slower, ["Test", "Change", "Duration"], timed)}
${table("Faster by more than " + share, diff.faster, ["Test", "Change", "Duration"], timed)}
</main></body></html>
`
}
