// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {execFile} from "node:child_process"
import {createHash} from "node:crypto"
import {mkdir, mkdtemp, rm, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {promisify} from "node:util"
import {BALLOT_CAPTURE, BALLOT_CASE} from "./index.mjs"

const api = "repos/sequentech/step/actions"
// The battery's Explorer and the PC-08 browser capture, as robot-election.yml uploads them.
export const ARTIFACTS = /^election-test-explorer-(battery|ballot)-[a-z0-9.-]+$/
const limit = 256 * 1024 * 1024

async function command(binary, args, maxBuffer) {
    try {
        const {stdout} = await promisify(execFile)(binary, args, {encoding: "buffer", timeout: 120000, maxBuffer})
        return stdout
    } catch {
        throw new Error(binary === "gh" ? "Check gh authentication and Actions read access to sequentech/step" :
            "Could not read the requested file with unzip")
    }
}

// Never extract a tree or serve downloaded scripts. Treat the embedded JSON as
// input to the same parser used for local runs; reconstruct known paths only.
export async function unpack(archive, work, prefix) {
    const member = (name, size) => command("unzip", ["-p", archive, name], size)
    const html = (await member("index.html", limit)).toString("utf8")
    const data = /<script type="application\/json" id="data">([^<]+)<\/script>/.exec(html)
    if (!data) throw new Error("Missing Explorer data")
    const report = JSON.parse(data[1])
    if (!report || !Array.isArray(report.runs) || !Array.isArray(report.tests) || !report.tests.length) {
        throw new Error("Invalid Explorer data")
    }
    for (const [index, run] of report.runs.entries()) {
        const shard = /^([a-z0-9._-]+) · /i.exec(run.label || "")?.[1]
        const dir = join(work, prefix + "-" + index, ...(shard ? ["robot-election-shard-" + shard] : []))
        await mkdir(dir, {recursive: true})
        const tests = report.tests.filter(test => test.run === index)
        if (run.name === "Voting Portal capture") {
            const [test] = tests
            if (!test || test.id !== BALLOT_CASE) throw new Error("Unexpected scenario")
            const artifacts = []
            if (test.preview && test.status === "passed") {
                await writeFile(join(dir, BALLOT_CAPTURE), await member("downloads/" + BALLOT_CAPTURE, 2 * 1024 * 1024))
                artifacts.push({path: BALLOT_CAPTURE, kind: "png"})
            }
            const legacy = {passed: "passed", failed: "failed", skipped: "skipped", "not-run": "pending"}
            await writeFile(join(dir, "run.json"), JSON.stringify({
                schemaVersion: 1, caseId: BALLOT_CASE, title: test.name, status: legacy[test.status],
                durationMs: test.durationMs, artifacts,
                steps: test.steps.map(step => ({title: step.title, status: legacy[step.status], detail: step.message})),
            }))
            continue
        }
        // The same validation as a local run: schema 2, known fields only.
        const {name, generator, generated, metadata, status, durationMs, errors, complete} = run
        await writeFile(join(dir, complete ? "explorer.json" : "explorer.jsonl"), complete ?
            JSON.stringify({schemaVersion: 2, name, generator, generated, metadata, status, durationMs, errors, tests}) :
            [JSON.stringify({schemaVersion: 2, kind: "run", name, generator, generated, metadata}),
                ...tests.map(test => JSON.stringify({...test, kind: "test"}))].join("\n") + "\n")
    }
}

export async function loadRun(id, collect) {
    if (!/^[1-9][0-9]{0,18}$/.test(id)) throw new Error("Use a numeric Actions run ID")
    const get = path => command("gh", ["api", "--hostname", "github.com", api + path], limit)
    const {artifacts} = JSON.parse(await get("/runs/" + id + "/artifacts?per_page=100"))
    const selected = artifacts.filter(item => ARTIFACTS.test(item.name) && !item.expired)
    if (!selected.length) throw new Error("No saved Explorer artifact available for this run")
    if (new Set(selected.map(item => item.name)).size !== selected.length) throw new Error("Duplicate artifact")
    const work = await mkdtemp(join(tmpdir(), "step-actions-"))
    try {
        for (const [index, item] of selected.entries()) {
            if (!Number.isSafeInteger(item.id) || item.id <= 0 || item.size_in_bytes > limit) {
                throw new Error("Invalid Explorer artifact")
            }
            const data = await get("/artifacts/" + item.id + "/zip")
            if (item.digest !== "sha256:" + createHash("sha256").update(data).digest("hex")) {
                throw new Error("Explorer archive digest mismatch")
            }
            const archive = join(work, "artifact-" + index + ".zip")
            await writeFile(archive, data)
            await unpack(archive, work, "artifact-" + index)
            await rm(archive)
        }
        return await collect(work)
    } finally {
        await rm(work, {recursive: true, force: true})
    }
}
