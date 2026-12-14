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
    for (const row of rows) {
        lines.push("### " + cell(row.title) + " · " + statuses[row.status], "")
        lines.push("| Step | Result |", "| --- | --- |")
        for (const step of row.steps) {
            lines.push("| " + cell(step.title) + " | " + statuses[step.status] + " |")
        }
        lines.push("")
        for (const step of row.steps.filter(step => step.status === "failed")) {
            lines.push("**Failed step:** " + cell(step.title), "")
            for (const [key, name] of [["detail", "Why"], ["expected", "Expected"], ["actual", "Actual"]]) {
                if (step[key]) lines.push("- **" + name + ":** " + cell(step[key]))
            }
            lines.push("")
        }
        if (row.tally && row.status === "passed") {
            const tally = Object.entries(row.tally.candidate_totals).map(([name, count]) => cell(name) + " " + count)
            lines.push("**Tally:** " + tally.join(", "), "")
        }
    }
    const markdown = lines.join("\n") + "\n"
    if (Buffer.byteLength(markdown) > 512 * 1024) throw new Error("Summary is too large")
    return markdown
}

if (process.argv[1] && import.meta.url === pathToFileURL(await realpath(process.argv[1])).href) {
    const [root] = process.argv.slice(2)
    if (!root) throw new Error("Usage: node summary.mjs RUN_DIR")
    process.stdout.write(summarize(await snapshot(await realpath(root))))
}
