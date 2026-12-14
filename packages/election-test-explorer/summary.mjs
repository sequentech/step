// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {realpath} from "node:fs/promises"
import {pathToFileURL} from "node:url"
import {snapshot} from "./index.mjs"

const statuses = {
    passed: "Passed", failed: "Failed", running: "Incomplete",
    skipped: "Skipped", pending: "Not reached",
}

// Render evidence as text, not arbitrary GitHub Markdown, links, or HTML.
function cell(value) {
    return value.replace(/[\r\n\t]+/g, " ").replace(/[^\p{L}\p{N} .,;?!()+=−–→]/gu,
        char => "&#" + char.codePointAt(0) + ";")
}

export function summarize(rows) {
    const lines = ["## Election Test Explorer", ""]
    if (!rows.length) return lines.concat("No test recorded a result.", "").join("\n")
    lines.push(rows.length + (rows.length === 1 ? " scenario recorded." : " scenarios recorded."), "")
    const totals = Object.keys(statuses).map(status =>
        statuses[status] + ": " + rows.filter(row => row.status === status).length)
    lines.push(totals.join(" · "), "")
    const prioritized = [
        ...rows.filter(row => row.status !== "passed"),
        ...rows.filter(row => row.status === "passed"),
    ]
    let shown = 0
    let bytes = Buffer.byteLength(lines.join("\n"))
    for (const row of prioritized) {
        const section = []
        section.push("### " + cell(row.title) + " · " + statuses[row.status], "")
        section.push("| Step | Result |", "| --- | --- |")
        for (const step of row.steps) {
            section.push("| " + cell(step.title) + " | " + statuses[step.status] + " |")
        }
        section.push("")
        for (const step of row.steps.filter(step => step.status === "failed")) {
            section.push("**Failed step:** " + cell(step.title), "")
            for (const [key, name] of [["detail", "Why"], ["expected", "Expected"], ["actual", "Actual"]]) {
                if (step[key]) section.push("- **" + name + ":** " + cell(step[key]))
            }
            section.push("")
        }
        if (row.setup && row.status === "passed") {
            const {election, district, method, seats, min, max, candidates} = row.setup
            section.push("**Verified demo:** " + [election, district, method].map(cell).join(" · ") +
                " · " + seats + " seats", "",
                "**Ballot:** Select " + min + " to " + max + " from " + candidates.map(cell).join(", "), "")
        }
        if (row.tally && row.status === "passed") {
            const tally = Object.entries(row.tally.candidate_totals).map(([name, count]) => cell(name) + " " + count)
            section.push("**Tally:** " + tally.join(", "), "")
        }
        const size = Buffer.byteLength(section.join("\n")) + 1
        if (bytes + size > 500 * 1024) break
        lines.push(...section)
        bytes += size
        shown++
    }
    if (shown < rows.length) {
        lines.push("Showing " + shown + " of " + rows.length + " scenarios. Download the full Explorer for all details.", "")
    }
    const markdown = lines.join("\n") + "\n"
    return markdown
}

if (process.argv[1] && import.meta.url === pathToFileURL(await realpath(process.argv[1])).href) {
    const [root] = process.argv.slice(2)
    if (!root) throw new Error("Usage: node summary.mjs RUN_DIR")
    process.stdout.write(summarize(await snapshot(await realpath(root))))
}
