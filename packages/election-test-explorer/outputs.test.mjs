// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The run's other outputs as the collector reads them beside the lanes: coverage, enum
// variants, benchmarks, random elections, families and the history of full runs.
import {strict as assert} from "node:assert"
import {execFileSync} from "node:child_process"
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {fileURLToPath} from "node:url"
import {Script} from "node:vm"
import {build, readFamilies, snapshot} from "./index.mjs"

const cli = fileURLToPath(new URL("index.mjs", import.meta.url))
const commit = "0123456789abcdef0123456789abcdef01234567"
const story = {
    id: "Stack lane.Tally.Alice wins", suite: "Stack lane.Tally", name: "Alice wins", tags: ["lane-stack"], status: "failed",
    source: "scripts/e2e/robot/battery/tally/tally.robot", durationMs: 1200, message: "Alice: expected 4, got 3",
    steps: [{title: "Then Alice has 4 votes", status: "failed", message: "Alice: expected 4, got 3", durationMs: 1100}],
}
const lane = {schemaVersion: 2, generator: "step-robot", generated: "2026-12-15T10:00:00.000000", name: "Stack lane", status: "failed",
    durationMs: 1300, errors: [], tests: [story, {...story, id: "Stack lane.Tally.Bob", name: "Bob", status: "passed", message: undefined,
        steps: []}],
    metadata: {"Background seed": "7", Product: "ovcs", Lane: "stack", Paths: "tally", Commit: commit, "Run id": "42"}}
const rowStates = {denominator: 1, states: {covered: 1}, rows: [{scope: "contest", field: "counting_algorithm", state: "covered",
    values: {"plurality-at-large": "covered"}, value_credits: {"plurality-at-large": {behaviour: "covered"}},
    cases: [{case: "Alice wins", suite: story.source, lane: "stack", value: "plurality-at-large", credit: "behaviour", verdict: "FAIL"}]}]}
const enumVariants = {version: 1, product: "ovcs", enums: [{enum: "CountingAlgorithm", rows: ["contest.counting_algorithm"],
    variants: [{variant: "plurality-at-large", documented: true, state: "runtime", credits: ["behaviour"], cases: [{name: "Alice wins"}]}]}]}
const benchmark = {version: 1, product: "ovcs", commit, recorded_at: "2026-12-16T18:22:03Z", discarded: false,
    metrics: [{key: "tally", metric: "tally time", unit: "s", direction: "lower", value: 10, verdict: "within", allowed: 12, recorded: [9, 11]}]}
const random = {version: 1, seed: 7, lane: "stack", test: "Alice wins", replay: "scripts/e2e/run-battery.sh --seed 7",
    expected: {Alice: 4}, actual: {Alice: 3}}

async function results(t, extra = async () => {}) {
    const dir = await mkdtemp(join(tmpdir(), "election-test-explorer-outputs-"))
    t.after(() => rm(dir, {recursive: true, force: true}))
    const put = async (path, data) => {
        await mkdir(join(dir, path, ".."), {recursive: true})
        await writeFile(join(dir, path), typeof data === "string" ? data : JSON.stringify(data))
    }
    await put("robot/stack/explorer/explorer.json", lane)
    await put("coverage/row-states.json", rowStates)
    await put("coverage/enum-variants.json", enumVariants)
    await put("benchmarks/run.json", benchmark)
    // An older run's benchmark is only read without benchmarks/, and is never a PC-08 capture.
    await put("tally-benchmark/run.json", {benchmark: {ballots: 1}, seconds: 1})
    await put("random-election/7.json", random)
    await extra(put, dir)
    return dir
}

test("a results directory's coverage, benchmarks and random elections reach the report", async t => {
    const report = await snapshot(await results(t))
    assert.equal(report.runs.length, 1)
    assert.equal(report.runs[0].product, "ovcs")
    assert.equal(report.coverage.rowStates.rows[0].field, "counting_algorithm")
    assert.equal(report.coverage.enumVariants.enums[0].enum, "CountingAlgorithm")
    assert.deepEqual(report.benchmarks.map(item => [item.shard, item.metrics[0].verdict]), [["", "within"]])
    const alice = report.tests.find(item => item.name === "Alice wins")
    assert.deepEqual(alice.randomElections.map(item => item.seed), ["7"])
    assert.equal(report.tests.find(item => item.name === "Bob").randomElections, undefined)
    // This checkout's families, read from the battery.
    assert.deepEqual(report.families.map(family => family.key), ["access", "ballot", "portal", "tally"])
    assert.equal(report.problems, undefined)
})

test("an invalid output is left out with a problem and never stops the report", async t => {
    const dir = await results(t, async put => {
        await put("coverage/enum-variants.json", {version: 1, enums: [{enum: "X", variants: [{variant: "a", state: "javascript:alert(1)"}]}]})
        await put("benchmarks/run.json", "{")
        await put("random-election/8.json", {...random, seed: 8, test: {name: "x"}})
        await put("random-election/notes.json", random)
    })
    const report = await snapshot(dir)
    assert.ok(report.coverage.rowStates)
    assert.equal(report.coverage.enumVariants, undefined)
    // The broken benchmarks/run.json is not replaced by the older format beside it.
    assert.equal(report.benchmarks, undefined)
    assert.equal(report.tests.find(item => item.name === "Alice wins").randomElections.length, 1)
    assert.equal(report.problems.length, 3)
    assert.match(report.problems.join("\n"), /enum-variants\.json: enum 1 variant 1 state is not one of/)
    assert.match(report.problems.join("\n"), /benchmarks\/run\.json: Invalid election test JSON/)
    assert.match(report.problems.join("\n"), /random-election\/8\.json: the test is not a name/)
    assert.doesNotMatch(JSON.stringify(report), /javascript:/)
})

test("the given coverage wins, and several shards' own coverage is named, not merged", async t => {
    const dir = await results(t, async put => {
        await put("robot-election-shard-a/coverage/row-states.json", {rows: []})
        await put("combined/row-states.json", {rows: [{...rowStates.rows[0], field: "combined"}]})
    })
    const several = await snapshot(dir)
    assert.equal(several.coverage, undefined)
    assert.match(several.problems[0], /2 results directories have a coverage report/)
    const given = await snapshot(dir, {coverage: join(dir, "combined")})
    assert.equal(given.coverage.rowStates.rows[0].field, "combined")
    assert.equal(given.coverage.enumVariants, undefined)
    const missing = await snapshot(dir, {coverage: join(dir, "nowhere")})
    assert.match(missing.problems.join("\n"), /--coverage .* has no readable row-states\.json/)
})

test("a saved report's families are used instead of this checkout's, each one checked", async t => {
    const dir = await results(t, async put => {
        await put("families/one/family.json", {name: "One", factors: [{name: "x", levels: ["a"]}], rows: [{id: "R1", settings: {x: "a"}}]})
        await put("families/two/family.json", {name: "Two", factors: "x", rows: []})
        await put("families/Bad Name/family.json", {name: "Three", factors: [], rows: []})
    })
    const report = await snapshot(dir)
    assert.deepEqual(report.families.map(family => [family.key, family.name]), [["one", "One"]])
    assert.match(report.problems.join("\n"), /two\/family\.json: factors is not a list/)
    assert.deepEqual(await readFamilies(join(dir, "absent"), []), [])
})

test("the history command records full runs and the export shows them for the report's tests", async t => {
    const dir = await results(t)
    const history = join(dir, "cache", "history.json")
    execFileSync(process.execPath, [cli, "history", dir, history, "--date", "2026-12-15T02:17:00Z"])
    let data = JSON.parse(await readFile(history, "utf8"))
    assert.deepEqual(data.runs.map(run => [run.runId, run.commit]), [["42", commit]])
    // The same commit passing in another run makes the failure flaky.
    const passed = JSON.parse(JSON.stringify(lane))
    passed.tests[0].status = "passed"
    passed.metadata["Run id"] = "43"
    await writeFile(join(dir, "robot", "stack", "explorer", "explorer.json"), JSON.stringify(passed))
    execFileSync(process.execPath, [cli, "history", dir, history, "--date", "2026-12-16T02:17:00Z", "--keep", "5"])
    data = JSON.parse(await readFile(history, "utf8"))
    assert.deepEqual(data.runs.map(run => run.runId), ["42", "43"])
    const report = await snapshot(dir, {history})
    assert.deepEqual(report.history.tests["Stack lane.Tally.Alice wins"], [[0, "failed", 1200], [1, "passed", 1200]])
    // A re-run's attempt joins the run's first attempt instead of replacing it.
    execFileSync(process.execPath, [cli, "history", dir, history, "--run-id", "42", "--attempt", "2", "--date", "2026-12-16T03:00:00Z"])
    data = JSON.parse(await readFile(history, "utf8"))
    assert.deepEqual(data.runs.map(run => [run.runId, run.attempt]), [["42", 1], ["43", 1], ["42", 2]])
    assert.throws(() => execFileSync(process.execPath, [cli, "history", dir, history, "--attempt", "0"], {stdio: "pipe"}), /attempt/)
    // A history that cannot be read (damaged, or a newer format) is never replaced by this run alone.
    for (const unreadable of ["{not json", JSON.stringify({...data, version: 2})]) {
        await writeFile(history, unreadable)
        assert.throws(() => execFileSync(process.execPath, [cli, "history", dir, history, "--run-id", "44", "--date", "2026-12-17T02:17:00Z"],
            {stdio: "pipe"}), /cannot be read, so it is left as it is/)
        assert.equal(await readFile(history, "utf8"), unreadable)
    }
    assert.throws(() => execFileSync(process.execPath, [cli, "history", dir], {stdio: "pipe"}), /Usage/)
})

test("the exported page carries the outputs and its script still compiles", async t => {
    const dir = await results(t)
    const out = join(dir, "artifact")
    await build(dir, out)
    const html = await readFile(join(out, "index.html"), "utf8")
    const report = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    assert.ok(report.coverage && report.benchmarks && report.families)
    assert.equal(report.tests[0].randomElections[0].seed, "7")
    const script = html.match(/<script>([\s\S]*?)<\/script>/)[1]
    new Script(script)
    for (const name of ["const Replay =", "const Insights =", "function coverageView", "function familiesView"]) assert.ok(script.includes(name), name)
    assert.doesNotMatch(html, /<(?:link|script) [^>]*(?:src|href)=/)
})

const hasZip = (() => {
    try {
        for (const tool of ["zip", "unzip"]) execFileSync(tool, ["-v"], {stdio: "ignore"})
        return true
    } catch {
        return false
    }
})()

test("a saved report's outputs read back through the Actions reader as they were", {skip: !hasZip && "needs zip and unzip"}, async t => {
    const {unpack} = await import("./actions.mjs")
    const dir = await results(t)
    // Outside the results directory, whose reading would find the restored lanes again.
    const elsewhere = await mkdtemp(join(tmpdir(), "election-test-explorer-saved-"))
    t.after(() => rm(elsewhere, {recursive: true, force: true}))
    const history = join(elsewhere, "history.json")
    execFileSync(process.execPath, [cli, "history", dir, history, "--date", "2026-12-15T02:17:00Z"])
    const out = join(elsewhere, "saved")
    await build(dir, out, {history})
    const archive = join(elsewhere, "saved.zip")
    execFileSync("zip", ["-qr", archive, "index.html"], {cwd: out})
    const work = join(elsewhere, "work")
    await mkdir(work)
    const {history: restored, problems} = await unpack(archive, work, "artifact-0", {product: "release-10.1", commit: "f".repeat(40), runId: "9"})
    assert.deepEqual(problems, (await snapshot(dir, {history})).problems ?? [])
    const [before, after] = [await snapshot(dir, {history}), await snapshot(work, {history: restored})]
    for (const key of ["coverage", "benchmarks", "families", "history"]) assert.deepEqual(after[key], before[key], key)
    assert.deepEqual(after.tests.map(item => item.randomElections), before.tests.map(item => item.randomElections))
    // The run's own metadata wins over what the artifact's name and the run say.
    assert.deepEqual([after.runs[0].product, after.runs[0].metadata["Run id"], after.runs[0].metadata.Commit], ["ovcs", "42", commit])
})
