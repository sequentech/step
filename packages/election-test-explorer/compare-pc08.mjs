// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {constants} from "node:fs"
import {open} from "node:fs/promises"
import {pathToFileURL} from "node:url"

const MAX_REPORT = 2 * 1024 * 1024

async function readReport(path) {
    const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
        const stat = await file.stat()
        if (!stat.isFile() || stat.nlink !== 1 || stat.size > MAX_REPORT) return ""
        const data = Buffer.alloc(stat.size + 1)
        let count = 0
        while (count < data.length) {
            const {bytesRead} = await file.read(data, count, data.length - count, count)
            if (!bytesRead) break
            count += bytesRead
        }
        return count === stat.size ? data.subarray(0, count).toString("utf8") : ""
    } finally {
        await file.close()
    }
}

export function exactPassingReport(html, caseId, sha, ballotPath) {
    if (!/^[0-9a-f]{40}$/.test(sha) || html.length > MAX_REPORT) return false
    const matches = [...html.matchAll(/<script type="application\/json" id="data">([^<]+)<\/script>/g)]
    if (matches.length !== 1) return false
    try {
        const rows = JSON.parse(matches[0][1])
        if (!Array.isArray(rows) || rows.length !== 1) return false
        const row = rows[0]
        return row.caseId === caseId && row.sha === sha && row.status === "passed"
            && Array.isArray(row.steps) && row.steps.length > 0 && row.steps.every(step => step.status === "passed")
            && row.preview?.path === "./downloads/" + ballotPath
    } catch {
        return false
    }
}

async function matches(path, caseId, sha, ballotPath) {
    try {
        return exactPassingReport(await readReport(path), caseId, sha, ballotPath)
    } catch {
        return false
    }
}

async function main(sha, robotPath, nativePath) {
    // Saved HTML stays inert; never echo artifact text/paths.
    const robot = process.env.ROBOT_READY === "true"
        && await matches(robotPath, "pc08-voting-portal-ballot", sha, "ballot-screen.png")
    const native = process.env.NATIVE_PASS === "true"
        && await matches(nativePath, "pc08-native-browser", sha, "pc08-native-ballot.png")
    const wording = ok => ok ? "Passed on this exact build" : "No verified passing evidence on this exact build"
    console.log(`### Optional PC-08 comparison\n\n- Robot (authoritative): ${wording(robot)}\n- Native pilot: ${wording(native)}\n`)
    console.log(robot && native
        ? "Both implementations recorded a pass and an unmarked ballot capture. This is not a coverage substitution."
        : "Comparison incomplete. Robot remains authoritative.")
    if (!(robot && native)) process.exitCode = 1
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    await main(...process.argv.slice(2))
}
