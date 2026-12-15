// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {realpath} from "node:fs/promises"
import {pathToFileURL} from "node:url"
import {snapshot} from "./index.mjs"

const NAMES = {passed: "Passed", failed: "Failed", skipped: "Skipped", "not-run": "Not run", running: "Incomplete"}
const LIMIT = 500 * 1024

// Render evidence as text, not arbitrary GitHub Markdown, links, or HTML.
export function cell(value) {
    return String(value).replace(/[\r\n\t]+/g, " ").replace(/[^\p{L}\p{N} .,;?!()+=−–→]/gu,
        char => "&#" + char.codePointAt(0) + ";")
}

// The deepest failed step on the path to a test's failure: the sentence a reader acts on.
function failedPath(steps, path = []) {
    const failed = steps.find(step => step.status === "failed")
    if (!failed) return path
    return failedPath(failed.steps || [], path.concat(failed))
}

export function summarize(report) {
    const {runs, tests} = report
    const lines = ["## Election Test Explorer", ""]
    if (!tests.length) return lines.concat("No test recorded a result.", "").join("\n") + "\n"
    lines.push("| Lane | Status | Passed | Failed | Skipped | Not run |", "| --- | --- | --- | --- | --- | --- |")
    for (const run of runs) {
        const {counts} = run
        lines.push("| " + [cell(run.label || run.name), NAMES[run.complete ? run.status : "running"], counts.passed,
            counts.failed, counts.skipped, counts["not-run"]].join(" | ") + " |")
    }
    lines.push("")
    const failed = tests.filter(test => test.status === "failed")
    if (!failed.length) {
        lines.push("No test failed.", "")
        return lines.join("\n") + "\n"
    }
    lines.push("### " + failed.length + (failed.length === 1 ? " failed test" : " failed tests"), "")
    let bytes = Buffer.byteLength(lines.join("\n"))
    let shown = 0
    for (const test of failed) {
        const section = ["**" + cell(test.name) + "**", "",
            "- **Suite:** " + cell(test.suite) + (test.source ? " (" + cell(test.source + (test.line ? ":" + test.line : "")) + ")" : "")]
        const path = failedPath(test.steps)
        if (path.length) section.push("- **Failed step:** " + path.map(step => cell(step.title)).join(" → "))
        if (test.message) section.push("- **Message:** " + cell(test.message.slice(0, 600)))
        section.push("")
        const size = Buffer.byteLength(section.join("\n")) + 1
        if (bytes + size > LIMIT) break
        lines.push(...section)
        bytes += size
        shown++
    }
    if (shown < failed.length) {
        lines.push("Showing " + shown + " of " + failed.length + " failed tests. Download the Explorer for all details.", "")
    }
    return lines.join("\n") + "\n"
}

if (process.argv[1] && import.meta.url === pathToFileURL(await realpath(process.argv[1])).href) {
    const [root] = process.argv.slice(2)
    if (!root) throw new Error("Usage: node summary.mjs RUN_DIR")
    process.stdout.write(summarize(await snapshot(await realpath(root))))
}
