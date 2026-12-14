// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {execFile} from "node:child_process"
import {createHash} from "node:crypto"
import {mkdir, mkdtemp, rm, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {promisify} from "node:util"

const api = "repos/sequentech/step/actions"
const native = "election-test-explorer-native-10-1"
const ballot = "election-test-explorer-ballot-10-1"
const limit = 16 * 1024 * 1024

async function command(binary, args, maxBuffer) {
    try {
        const {stdout} = await promisify(execFile)(binary, args, {encoding: "buffer", timeout: 60000, maxBuffer})
        return stdout
    } catch {
        throw new Error(binary === "gh" ? "Check gh authentication and Actions read access to sequentech/step" :
            "Could not read the requested file with unzip")
    }
}

// Never extract a tree or serve downloaded scripts. Treat the embedded JSON as
// input to the same parser used for local runs; reconstruct known paths only.
export async function unpack(archive, work, isBallot) {
    const member = (name, size) => command("unzip", ["-p", archive, name], size)
    const html = await member("index.html", limit)
    const data = /<script type="application\/json" id="data">([^<]+)<\/script>/.exec(html.toString("utf8"))
    if (!data) throw new Error("Missing Explorer data")
    const cases = JSON.parse(data[1])
    if (!Array.isArray(cases) || !cases.length || cases.length > 5000) throw new Error("Invalid case count")
    const seen = new Set()
    for (const [i, row] of cases.entries()) {
        if (seen.has(row.caseId)) throw new Error("Duplicate case ID")
        seen.add(row.caseId)
        if ((row.caseId === "pc08-voting-portal-ballot") !== isBallot) throw new Error("Unexpected scenario")
        const dir = join(work, (isBallot ? "ballot-" : "native-") + i)
        await mkdir(dir)
        const artifacts = []
        if (row.tally && row.status === "passed") {
            await writeFile(join(dir, "tally-summary.json"), JSON.stringify(row.tally))
            artifacts.push({path: "tally-summary.json"})
        }
        const download = async (path, kind) => {
            await writeFile(join(dir, path), await member("downloads/" + path, 2 * 1024 * 1024))
            artifacts.push({path, kind})
        }
        if (row.preview && row.status === "passed") {
            if (isBallot) await download("ballot-screen.png", "png")
            else if (row.caseId === "pc08-native-browser") await download("pc08-native-ballot.png", "png")
        }
        if (row.caseId === "plurality-five-ballot" && row.status === "passed") {
            for (const path of ["election-setup.json", "tally-report.html"]) {
                if (row.downloads?.some(file => file.name === path)) await download(path)
            }
        }
        const {caseId, title, status, steps, sha, durationMs} = row
        await writeFile(join(dir, "run.json"), JSON.stringify({
            schemaVersion: 1, caseId, title, status, steps, buildSha: sha, durationMs, artifacts, verifiedElectorate: row.verifiedElectorate,
        }))
    }
}

export async function loadRun(id, collect) {
    if (!/^[1-9][0-9]{0,18}$/.test(id)) throw new Error("Use a numeric Actions run ID")
    const get = path => command("gh", ["api", "--hostname", "github.com", api + path], limit)
    const {artifacts} = JSON.parse(await get("/runs/" + id + "/artifacts?per_page=100"))
    const selected = artifacts.filter(item => [native, ballot].includes(item.name) && !item.expired)
    if (!selected.length) throw new Error("No saved native or ballot Explorer artifact available for this run")
    if (new Set(selected.map(item => item.name)).size !== selected.length) throw new Error("Duplicate artifact")
    const work = await mkdtemp(join(tmpdir(), "step-actions-"))
    try {
        for (const item of selected) {
            if (!Number.isSafeInteger(item.id) || item.id <= 0 || item.size_in_bytes > limit) {
                throw new Error("Invalid Explorer artifact")
            }
            const data = await get("/artifacts/" + item.id + "/zip")
            if (item.digest !== "sha256:" + createHash("sha256").update(data).digest("hex")) {
                throw new Error("Explorer archive digest mismatch")
            }
            const archive = join(work, "artifact.zip")
            await writeFile(archive, data)
            await unpack(archive, work, item.name === ballot)
        }
        return await collect(work)
    } finally {
        await rm(work, {recursive: true, force: true})
    }
}
