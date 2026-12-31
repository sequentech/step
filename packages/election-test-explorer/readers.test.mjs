// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {readFile} from "node:fs/promises"
import {test} from "node:test"
import {ReaderError, readBenchmarks, readEnumVariants, readFamily, readLegacyBenchmark, readRandomElection,
    readRowStates} from "./readers.mjs"

const same = (reader, data) => assert.deepEqual(reader(JSON.parse(JSON.stringify(reader(data)))), reader(data))
const refused = (reader, data, pattern) => assert.throws(() => reader(data), error => error instanceof ReaderError &&
    (!pattern || pattern.test(error.message)), JSON.stringify(data).slice(0, 120))

const row = {
    scope: "contest.presentation", field: "blank_vote_policy", state: "covered", storage: "contract", behaviour: "covered",
    values: {allowed: "covered", warn: "covered"},
    value_credits: {allowed: {storage: "contract", behaviour: "covered", kinds: ["runtime", "admin"]}},
    readers: ["packages/sequent-core/src/x.rs"], bindings: [], binding_changed: false,
    reason: "r".repeat(30000),
    cases: [{case: "Row 01: Ada votes", suite: "scripts/e2e/robot/battery/ballot/ballot-meaning.robot", lane: "core",
        value: "allowed", observation: "observed", credit: "behaviour", verdict: "PASS", href: "javascript:alert(1)"}],
    if_every_named_case_passed: {state: "covered"},
}

test("row states keep the rows, their levels' states and credits and their cases, and nothing else", () => {
    const read = readRowStates({denominator: 1, states: {covered: 1}, credit_totals: {"behaviour covered": 1}, rows: [row], secret: "x"})
    assert.deepEqual(Object.keys(read), ["rows", "denominator", "states", "credit_totals"])
    const [kept] = read.rows
    assert.deepEqual(Object.keys(kept).sort(), ["behaviour", "cases", "field", "reason", "scope", "state", "storage", "value_credits", "values"])
    assert.deepEqual(kept.value_credits, {allowed: {storage: "contract", behaviour: "covered", kinds: ["runtime", "admin"]}})
    assert.equal(kept.cases[0].href, undefined)
    assert.ok(kept.reason.length < 4100)
    same(readRowStates, {rows: [row]})
    // A report without the credit split still reads.
    assert.deepEqual(readRowStates({rows: [{...row, value_credits: undefined}]}).rows[0].value_credits, {})
})

test("row states of the wrong shape are refused", () => {
    for (const data of [null, [], {rows: "all"}, {rows: [{...row, scope: 7}]}, {rows: [{...row, values: ["allowed"]}]},
        {rows: [{...row, values: {allowed: {state: "x"}}}]}, {rows: [{...row, cases: [{case: {name: "x"}}]}]},
        {rows: [{...row, cases: [{...row.cases[0], verdict: "x".repeat(5000)}]}]}, {rows: [row], denominator: -1},
        {rows: [row], states: {covered: "1".repeat(500)}}, {rows: Array.from({length: 5001}, () => row)},
        {rows: [{...row, value_credits: {allowed: "all"}}]}]) {
        refused(readRowStates, data)
    }
})

const variants = {
    version: 1, product: "ovcs",
    enums: [{enum: "BlankVotePolicy", source: "packages/sequent-core/src/ballot.rs", rows: ["contest.presentation.blank_vote_policy"],
        variants: [
            {variant: "allowed", documented: true, state: "runtime", credits: ["behaviour", 2], cases: [{source: "a.robot", name: "A", url: "javascript:x"}]},
            {variant: "legacy", documented: "yes", state: "missing", rationale: "No case yet.", extra: {}},
        ]}],
}

test("enum variants keep each variant's state, credits, cases and rationale", () => {
    const read = readEnumVariants(variants)
    assert.deepEqual(read.enums[0].variants[0], {variant: "allowed", documented: true, state: "runtime", credits: ["behaviour", "2"],
        cases: [{name: "A", source: "a.robot"}]})
    assert.deepEqual(read.enums[0].variants[1], {variant: "legacy", documented: false, state: "missing", credits: [], cases: [],
        rationale: "No case yet."})
    same(readEnumVariants, variants)
    for (const data of [{...variants, version: 2}, {...variants, enums: {}},
        {...variants, enums: [{...variants.enums[0], variants: [{...variants.enums[0].variants[0], state: "covered"}]}]},
        {...variants, enums: [{...variants.enums[0], variants: [{...variants.enums[0].variants[0], cases: ["A"]}]}]},
        {...variants, enums: [{...variants.enums[0], enum: ""}]}]) {
        refused(readEnumVariants, data)
    }
})

const benchmark = {
    version: 1, product: "ovcs", commit: "0123456", recorded_at: "2026-12-16T18:22:03Z", runner: {cpu: "CPU", cpus: 16, token: "x"},
    calibration: {score: 9698}, discarded: false,
    metrics: [{key: "tally/wall", case: "100,000 ballots", metric: "tally time", unit: "s", direction: "lower", kind: "wall",
        value: 231.4, verdict: "within", allowed: 250, tolerance: 0.1, recorded: Array.from({length: 300}, (_, i) => 200 + i)}],
}

test("benchmarks keep each metric's value, allowance, verdict and the last 200 recorded runs", () => {
    const read = readBenchmarks(benchmark)
    assert.deepEqual(read.runner, {cpu: "CPU", cpus: 16})
    assert.equal(read.calibration, undefined)
    assert.equal(read.metrics[0].recorded.length, 200)
    assert.equal(read.metrics[0].recorded[0], 300)
    same(readBenchmarks, benchmark)
    const metric = benchmark.metrics[0]
    for (const data of [{...benchmark, version: 0}, {...benchmark, metrics: [{...metric, value: "fast"}]},
        {...benchmark, metrics: [{...metric, value: 1e300}]}, {...benchmark, metrics: [{...metric, value: Infinity}]},
        {...benchmark, metrics: [{...metric, verdict: "great"}]}, {...benchmark, metrics: [{...metric, direction: "sideways"}]},
        {...benchmark, metrics: [{...metric, recorded: [1, "2"]}]}, {...benchmark, runner: {cpus: -1}},
        {...benchmark, metrics: [{...metric, unit: "s".repeat(41)}]}]) {
        refused(readBenchmarks, data)
    }
})

// Review round 4: "worse" (a higher-is-better value) was refused, and a drift-widened, unjudged
// or missing value could not be shown.
test("benchmarks show worse, unjudged and missing values, and a widened tolerance", () => {
    const metric = benchmark.metrics[0]
    const run = {...benchmark, unjudged: true, drift: 0.31, metrics: [
        {...metric, verdict: "worse", direction: "higher"},
        {...metric, verdict: "within", drift: 0.12},
        {...metric, verdict: "unjudged", allowed: null, tolerance: null},
        {...metric, verdict: "missing", value: null, allowed: null, tolerance: null, recorded: [],
            reason: "STEP_ROBOT_BALLOT_BOX_PG_URL is not set"},
    ]}
    const read = readBenchmarks(run)
    assert.equal(read.unjudged, true)
    assert.equal(read.drift, 0.31)
    assert.deepEqual(read.metrics.map(item => item.verdict), ["worse", "within", "unjudged", "missing"])
    assert.equal(read.metrics[1].drift, 0.12)
    assert.equal(read.metrics[3].value, undefined)
    assert.equal(read.metrics[3].reason, "STEP_ROBOT_BALLOT_BOX_PG_URL is not set")
    refused(readBenchmarks, {...run, metrics: [{...metric, verdict: "missing"}]})
    refused(readBenchmarks, {...run, metrics: [{...metric, verdict: "within", value: null}]})
})

// Review round 5: each case's waits for the idle stack and its drift per calibration are shown.
test("benchmarks read each case's calibrations", () => {
    const cases = [
        {case: "Load", remeasured: true, drift: {single: 0.01, multi: 0.24},
            idle: {before: {waited_seconds: 3.5, idle: true, cores: 0.4}, after: {waited_seconds: 180, idle: false, cores: 2.1}},
            calibration: {before: {single: 9500, multi: 92000}, after: {single: 9400, multi: 70000}}},
        {case: "Tally", drift: {single: 0.02, multi: null}, idle: {before: {waited_seconds: 0, idle: null, cores: null}}},
    ]
    const read = readBenchmarks({...benchmark, cases})
    assert.deepEqual(read.cases, [
        {case: "Load", remeasured: true, drift: {single: 0.01, multi: 0.24},
            before: {waited_seconds: 3.5, idle: true, cores: 0.4}, after: {waited_seconds: 180, idle: false, cores: 2.1}},
        {case: "Tally", remeasured: false, drift: {single: 0.02}, before: {waited_seconds: 0, idle: null}},
    ])
    assert.equal(readBenchmarks(benchmark).cases, undefined)
    // Review round 6: the bound, the busiest containers and the first calibration after the
    // work; and whether the run read a history at all.
    const busy = {case: "Tally", remeasured: true, drift: {}, idle: {
        first_after: {waited_seconds: 180, idle: false, cores: 1.6, threshold: 0.75,
            busiest: [{service: "graphql-engine", cores: 1.2}, {service: "windmill", cores: null}]},
        after: {waited_seconds: 20, idle: false, cores: 1.5, threshold: 0.75, busiest: [], unknown: ["minio"]}},
        warnings: ["The stack did not go idle before the case's work"]}
    // Review round 7: the containers without a CPU sample are named.
    assert.deepEqual(readBenchmarks({...benchmark, cases: [busy]}).cases[0], {case: "Tally", remeasured: true, drift: {},
        first_after: {waited_seconds: 180, idle: false, cores: 1.6, threshold: 0.75,
            busiest: [{service: "graphql-engine", cores: 1.2}, {service: "windmill"}]},
        after: {waited_seconds: 20, idle: false, cores: 1.5, threshold: 0.75, unknown: ["minio"]},
        warnings: ["The stack did not go idle before the case's work"]})
    assert.equal(readBenchmarks({...benchmark, history: false}).history, false)
    assert.equal(readBenchmarks(benchmark).history, undefined)
    for (const bad of [{case: 3}, {case: "A", drift: {single: "x"}}, {case: "A", idle: {before: {waited_seconds: -1}}},
        {case: "A", idle: {after: {waited_seconds: 1, idle: "yes"}}},
        {case: "A", idle: {after: {waited_seconds: 1, busiest: [{service: 3}]}}},
        {case: "A", idle: {after: {waited_seconds: 1, unknown: [3]}}},
        {case: "A", warnings: [3]}]) {
        refused(readBenchmarks, {...benchmark, cases: [bad]})
    }
})

test("an older run's tally benchmark reads as one report-only metric with its recorded runs", async () => {
    const run = {benchmark: {product: "ovcs", electorate: 100000, areas: 10, ballots: 100000}, seconds: 231.42, calibration: 9698.07,
        runner: {cpu: "CPU", cpus: 16}, commit: "", recorded_at: "2026-12-16T18:22:03Z"}
    const read = readLegacyBenchmark(run, {runs: [{seconds: 220}, {seconds: 225}]})
    assert.deepEqual(read.metrics, [{key: "tally-seconds", case: "100000 ballots in 10 areas", metric: "tally time", unit: "s",
        direction: "lower", kind: "wall", value: 231.42, verdict: "report-only", recorded: [220, 225]}])
    assert.equal(read.commit, undefined)
    same(readBenchmarks, read)
    assert.deepEqual(readLegacyBenchmark(run).metrics[0].recorded, [])
    refused(data => readLegacyBenchmark(data), {seconds: 1})
    refused(data => readLegacyBenchmark(run, data), {runs: [{seconds: "slow"}]})
})

test("a random-election record keeps its seed, replay and data as plain JSON, bounded", () => {
    const record = {version: 1, seed: 7, lane: "stack", test: "A random election is tallied", replay: "scripts/e2e/run-battery.sh --seed 7",
        election: {contests: [{name: "<img src=x>", candidates: ["A", "B"]}]}, expected: {A: 4}, actual: {A: 3}, shrunk_from: 31, token: "x"}
    const read = readRandomElection(record)
    assert.deepEqual(read, {version: 1, seed: "7", test: record.test, lane: "stack", replay: record.replay, election: record.election,
        expected: {A: 4}, actual: {A: 3}, shrunk_from: 31})
    same(readRandomElection, record)
    let deep = {}
    for (let i = 0; i < 40; i++) deep = {deep}
    for (const data of [{...record, version: 2}, {...record, seed: "7; rm"}, {...record, seed: -1}, {...record, test: 5},
        {...record, election: deep}, {...record, election: "x".repeat(300 * 1024)}, {...record, actual: {a: Infinity}},
        {...record, replay: ["x"]}]) {
        refused(readRandomElection, data)
    }
})

test("every battery family of this checkout reads, keeps its grid and reads back the same", async () => {
    for (const name of ["access", "ballot", "portal", "tally"]) {
        const data = JSON.parse(await readFile(new URL("../../scripts/e2e/robot/battery/" + name + "/family.json", import.meta.url), "utf8"))
        const family = readFamily(data)
        assert.ok(family.factors.length >= 2 && family.rows.length >= family.factors.length, name)
        for (const row of family.rows) assert.ok(Object.keys(row.settings).every(factor => family.factors.some(item => item.name === factor)), name)
        same(readFamily, data)
    }
})

test("a family of the wrong shape is refused and unknown fields are dropped", () => {
    const family = {name: "F", factors: [{name: "x", levels: [1, true, "a"], reader: "secret"}],
        rows: [{id: "R1", case: "R1 case", settings: {x: 1}, expected: "e", href: "javascript:alert(1)"}],
        matched_controls: [{row: "R1", partner: "R0", factor: "x", must_differ: ["a"]}],
        four_corners: [{factors: ["x", "y"], rows: ["R1"], demonstrated: "d"}], provenance: "dropped"}
    const read = readFamily(family)
    assert.deepEqual(read, {name: "F", factors: [{name: "x", levels: ["1", "true", "a"]}],
        rows: [{id: "R1", case: "R1 case", settings: {x: "1"}, expected: "e"}],
        matched_controls: [{row: "R1", partner: "R0", factor: "x"}], four_corners: [{factors: ["x", "y"], rows: ["R1"], interaction: "d"}]})
    for (const data of [{...family, factors: "x"}, {...family, rows: [{id: {}}]}, {...family, rows: [{id: "R", settings: ["x"]}]},
        {...family, matched_controls: [{row: "R"}]}, {...family, four_corners: [{factors: [1], rows: []}]}, {...family, name: 1}]) {
        refused(readFamily, data)
    }
})
