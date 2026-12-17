// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Two runs compared test by test: status changes, tests only one of them has, and
// durations that changed by more than a share (20% by default). Rendered as a static page
// (no script, the Explorer's CSP) or as plain text.

export const DEFAULT_THRESHOLD = 0.2
// Below this, a duration change is noise: a test of 40 ms that takes 60 ms is not slower.
export const DEFAULT_MIN_MS = 1000
const STATUS_ORDER = ["failed", "not-run", "skipped", "passed"]
const NAMES = {passed: "Passed", failed: "Failed", skipped: "Skipped", "not-run": "Not run"}

const brief = test => ({id: test.id, name: test.name, suite: test.suite, status: test.status, durationMs: test.durationMs})

/**
 * `{changed, added, removed, slower, faster, counts}` between run `a` (before) and `b`
 * (after), tests matched by id. A duration change counts when both runs timed the test,
 * the longer time is at least `minMs` and the change is more than `threshold` of the first.
 */
export function diffReports(a, b, {threshold = DEFAULT_THRESHOLD, minMs = DEFAULT_MIN_MS} = {}) {
    const before = new Map(a.tests.map(test => [test.id, test]))
    const after = new Map(b.tests.map(test => [test.id, test]))
    const changed = [], added = [], removed = [], slower = [], faster = []
    for (const [id, test] of after) {
        const old = before.get(id)
        if (!old) {
            added.push(brief(test))
            continue
        }
        if (old.status !== test.status) changed.push({...brief(test), from: old.status, to: test.status})
        const [from, to] = [old.durationMs, test.durationMs]
        if (Number.isFinite(from) && Number.isFinite(to) && from > 0 && Math.max(from, to) >= minMs &&
            Math.abs(to - from) / from > threshold) {
            ;(to > from ? slower : faster).push({...brief(test), from, to, change: (to - from) / from})
        }
    }
    for (const [id, test] of before) if (!after.has(id)) removed.push(brief(test))
    const rank = status => STATUS_ORDER.indexOf(status)
    changed.sort((x, y) => rank(x.to) - rank(y.to) || x.id.localeCompare(y.id))
    slower.sort((x, y) => y.change - x.change || x.id.localeCompare(y.id))
    faster.sort((x, y) => x.change - y.change || x.id.localeCompare(y.id))
    for (const list of [added, removed]) list.sort((x, y) => x.id.localeCompare(y.id))
    return {changed, added, removed, slower, faster, counts: {before: before.size, after: after.size}, threshold, minMs}
}

export function seconds(ms) {
    return ms < 1000 ? ms + " ms" : (ms / 1000).toFixed(1) + " s"
}

const percent = share => (share > 0 ? "+" : "") + Math.round(share * 100) + "%"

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
Durations count when they changed by more than ${share} and one of them is at least ${escape(seconds(diff.minMs))}.</p></section>
${table("Status changes", diff.changed, ["Test", "Before", "After"], item => [test(item), `<td>${status(item.from)}</td>`, `<td>${status(item.to)}</td>`])}
${table("New tests", diff.added, ["Test", "Status"], item => [test(item), `<td>${status(item.status)}</td>`])}
${table("Removed tests", diff.removed, ["Test", "Status before"], item => [test(item), `<td>${status(item.status)}</td>`])}
${table("Slower by more than " + share, diff.slower, ["Test", "Change", "Duration"], timed)}
${table("Faster by more than " + share, diff.faster, ["Test", "Change", "Duration"], timed)}
</main></body></html>
`
}
