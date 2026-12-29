// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {execFile} from "node:child_process"
import {createHash} from "node:crypto"
import {mkdir, mkdtemp, rm, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {promisify} from "node:util"
import {MAX_FILE_BYTES, TEST_ID, readFileSafely, safeName} from "./evidence.mjs"
import {BALLOT_CAPTURE, BALLOT_CASE, CAPTURE_RUN} from "./capture.mjs"
import {historyFromPage} from "./history.mjs"
import {META} from "./replay.mjs"

const api = "repos/sequentech/step/actions"
// The battery's Explorer and the PC-08 browser capture, as robot-election.yml uploads them.
export const ARTIFACTS = /^election-test-explorer-(battery|ballot)-([a-z0-9.-]+)$/
// The product line each branch's artifact names.
const ARTIFACT_PRODUCTS = {ovcs: "ovcs", "10.1": "release-10.1"}
const FAMILY = /^[a-z0-9_-]{1,60}$/
const SEED = /^\d{1,20}$/
const limit = 256 * 1024 * 1024
const MAX_PROBLEMS = 200
const MAX_PROBLEM_LENGTH = 2000
// The run's artifacts are listed a page at a time; a run has far fewer than this.
const MAX_ARTIFACT_PAGES = 20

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
//
// `context` gives what an older artifact's runs may not say themselves: the product, the
// commit and the run id. The report's coverage, benchmarks, families, history and random
// elections go back as the files they were read from, for the same readers. Returns
// `{history, problems}`: the history file's path if the report has one, and the notes the
// report was saved with.
export async function unpack(archive, work, prefix, context = {}) {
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
        if (run.name === CAPTURE_RUN) {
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
        await unpackEvidence(member, dir, tests)
        await unpackRandomElections(dir, tests)
        // The same validation as a local run: schema 2, known fields only.
        const {name, generator, generated, status, durationMs, errors, complete, interrupted} = run
        if (run.metadata !== undefined && (!run.metadata || typeof run.metadata !== "object" || Array.isArray(run.metadata))) {
            throw new Error("Invalid Explorer data")
        }
        const metadata = {...run.metadata}
        for (const [key, value] of [[META.product, run.product || context.product], [META.commit, context.commit],
            [META.runId, context.runId]]) {
            if (!metadata[key] && typeof value === "string" && value) metadata[key] = value
        }
        await writeFile(join(dir, complete ? "explorer.json" : "explorer.jsonl"), complete ?
            JSON.stringify({schemaVersion: 2, name, generator, generated, metadata, status, durationMs, errors, tests,
                ...(interrupted === true ? {interrupted} : {})}) :
            [JSON.stringify({schemaVersion: 2, kind: "run", name, generator, generated, metadata}),
                ...tests.map(test => JSON.stringify({...test, kind: "test"}))].join("\n") + "\n")
    }
    const problems = (Array.isArray(report.problems) ? report.problems : []).filter(problem => typeof problem === "string")
        .slice(0, MAX_PROBLEMS).map(problem => problem.slice(0, MAX_PROBLEM_LENGTH))
    return {...await unpackOutputs(report, work, prefix), problems}
}

const json = value => JSON.stringify(value, null, 1)

// A run's random elections, beside its explorer.json as random-election/<seed>.json.
async function unpackRandomElections(dir, tests) {
    for (const test of tests) {
        for (const record of Array.isArray(test.randomElections) ? test.randomElections : []) {
            if (!SEED.test(record?.seed)) throw new Error("Invalid Explorer random election")
            await mkdir(join(dir, "random-election"), {recursive: true})
            await writeFile(join(dir, "random-election", record.seed + ".json"), json(record), {flag: "wx"}).catch(error => {
                if (error.code !== "EEXIST") throw error
            })
        }
    }
}

/** The report's coverage, benchmarks and families as files: `{history}`, its history's path if it has one. */
async function unpackOutputs(report, work, prefix) {
    if (report.coverage?.rowStates) {
        const dir = join(work, prefix + "-coverage", "coverage")
        await mkdir(dir, {recursive: true})
        await writeFile(join(dir, "row-states.json"), json(report.coverage.rowStates))
        if (report.coverage.enumVariants) await writeFile(join(dir, "enum-variants.json"), json(report.coverage.enumVariants))
    }
    for (const [index, entry] of (Array.isArray(report.benchmarks) ? report.benchmarks : []).entries()) {
        const {shard, ...benchmark} = entry || {}
        const parts = [work, prefix + "-benchmark-" + index]
        if (typeof shard === "string" && /^[a-z0-9._-]{1,100}$/i.test(shard)) parts.push("robot-election-shard-" + shard)
        await mkdir(join(...parts, "benchmarks"), {recursive: true})
        await writeFile(join(...parts, "benchmarks", "run.json"), json(benchmark))
    }
    for (const entry of Array.isArray(report.families) ? report.families : []) {
        const {key, ...family} = entry || {}
        if (!FAMILY.test(key)) throw new Error("Invalid Explorer family")
        await mkdir(join(work, "families", key), {recursive: true})
        await writeFile(join(work, "families", key, "family.json"), json(family), {flag: "wx"}).catch(error => {
            if (error.code !== "EEXIST") throw error
        })
    }
    if (!report.history) return {history: undefined}
    const path = join(work, prefix + "-history.json")
    await writeFile(path, json(historyFromPage(report.history)))
    return {history: path}
}

// A saved test's evidence goes back where a lane keeps it, with a manifest rebuilt from
// the saved fields; the local reader then checks it as it checks a lane's own.
async function unpackEvidence(member, dir, tests) {
    for (const test of tests) {
        const id = test.evidence?.id
        if (!id || !["failed", "story-sample"].includes(test.evidence.reason)) continue
        if (typeof id !== "string" || !TEST_ID.test(id)) throw new Error("Invalid Explorer evidence")
        const folder = join(dir, "evidence", id)
        await mkdir(folder, {recursive: true})
        const take = async entry => {
            const match = /^downloads\/\d{1,5}\/([^/]+)\/([^/]+)$/.exec(entry?.href || "")
            if (!match || match[1] !== id || !safeName(match[2])) throw new Error("Invalid Explorer evidence")
            await writeFile(join(folder, match[2]), await member(entry.href, MAX_FILE_BYTES), {flag: "wx"})
            return match[2]
        }
        const files = []
        for (const entry of Array.isArray(test.files) ? test.files : []) {
            files.push({file: await take(entry), kind: entry.kind, label: entry.label, mediaType: entry.mediaType})
        }
        const views = []
        for (const entry of Array.isArray(test.views) ? test.views : []) {
            views.push({file: await take(entry), kind: entry.kind, label: entry.label})
        }
        await writeFile(join(folder, "evidence.json"), JSON.stringify({version: 1, test: id, name: test.name,
            reason: test.evidence.reason, files, views, problems: test.evidence.problems}))
    }
}

export async function loadRun(id, collect) {
    if (!/^[1-9][0-9]{0,18}$/.test(id)) throw new Error("Use a numeric Actions run ID")
    const get = path => command("gh", ["api", "--hostname", "github.com", api + path], limit)
    const artifacts = []
    for (let page = 1; page <= MAX_ARTIFACT_PAGES; page++) {
        const listed = JSON.parse(await get("/runs/" + id + "/artifacts?per_page=100&page=" + page))
        if (!Array.isArray(listed?.artifacts)) throw new Error("Invalid Actions artifact list")
        artifacts.push(...listed.artifacts)
        if (listed.artifacts.length < 100 || artifacts.length >= (listed.total_count ?? 0)) break
    }
    // A re-run attempt uploads its own artifact of the same name: the newest one is the run's.
    const newest = new Map()
    for (const item of artifacts.filter(entry => ARTIFACTS.test(entry.name) && !entry.expired)) {
        if (!Number.isSafeInteger(item.id) || item.id <= 0) throw new Error("Invalid Explorer artifact")
        if (!newest.has(item.name) || item.id > newest.get(item.name).id) newest.set(item.name, item)
    }
    const selected = [...newest.values()]
    if (!selected.length) throw new Error("No saved Explorer artifact available for this run")
    // What older runs' data does not say: the run's id and commit, and the artifact's product.
    const info = JSON.parse(await get("/runs/" + id))
    const commit = /^[0-9a-f]{40}$/.test(info?.head_sha) ? info.head_sha : undefined
    const work = await mkdtemp(join(tmpdir(), "step-actions-"))
    try {
        const histories = [], saved = []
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
            const product = ARTIFACT_PRODUCTS[ARTIFACTS.exec(item.name)[2]]
            const unpacked = await unpack(archive, work, "artifact-" + index, {product, commit, runId: id})
            if (unpacked.history) histories.push(unpacked.history)
            saved.push(...unpacked.problems.map(problem => item.name + ": " + problem))
            await rm(archive)
        }
        // Only the run's own families: never this checkout's in their place.
        const loaded = await collect(work, {history: histories[0], savedFamiliesOnly: true})
        // The notes the report was saved with, then those of reading it back, each once.
        const problems = [...new Set([...saved, ...(loaded.report.problems || [])])].slice(0, MAX_PROBLEMS)
        if (problems.length) loaded.report.problems = problems

        // The temporary files go now; keep the evidence the report offers in memory.
        for (const item of loaded.downloads.values()) item.content = await readFileSafely(item.path, MAX_FILE_BYTES)
        return loaded
    } finally {
        await rm(work, {recursive: true, force: true})
    }
}
