// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {diffPage, diffReports, diffText, plannedShards} from "./diff.mjs"
import {compare} from "./index.mjs"

const item = (id, status, durationMs) => ({id, name: id.split(".").pop(), suite: "Stack lane.S", status, durationMs})
const before = {tests: [item("L.kept", "passed", 10000), item("L.broke", "passed", 1000), item("L.gone", "failed", 5),
    item("L.slow", "passed", 10000), item("L.fast", "passed", 10000), item("L.noise", "passed", 100), item("L.edge", "passed", 10000)]}
const after = {tests: [item("L.kept", "passed", 11000), item("L.broke", "failed", 1100), item("L.new", "passed", 3),
    item("L.slow", "passed", 15000), item("L.fast", "passed", 2000), item("L.noise", "passed", 900), item("L.edge", "passed", 12000)]}

test("status changes, new and removed tests and durations beyond 20% are found", () => {
    const diff = diffReports(before, after)
    assert.deepEqual(diff.changed.map(entry => [entry.id, entry.from, entry.to]), [["L.broke", "passed", "failed"]])
    assert.deepEqual(diff.added.map(entry => entry.id), ["L.new"])
    assert.deepEqual(diff.removed.map(entry => entry.id), ["L.gone"])
    // 10% and exactly 20% are not changes; 100 ms to 900 ms is under the one-second floor.
    assert.deepEqual(diff.slower.map(entry => [entry.id, entry.change]), [["L.slow", 0.5]])
    assert.deepEqual(diff.faster.map(entry => [entry.id, entry.change]), [["L.fast", -0.8]])
    assert.deepEqual(diffReports(before, after, {threshold: 0.05}).slower.map(entry => entry.id).sort(),
        ["L.broke", "L.edge", "L.kept", "L.slow"])
    assert.deepEqual(diffReports(before, after, {minMs: 0}).slower.map(entry => entry.id), ["L.noise", "L.slow"])
    assert.deepEqual(diff.counts, {before: 7, after: 7})
})

test("the text lists every finding, the page holds no script and escapes every name", () => {
    const evil = {tests: [{...item("L.<img src=x onerror=alert(1)>", "failed", 5), name: "</table><script>alert(1)</script>",
        suite: "\"'&"}]}
    const diff = diffReports({tests: []}, evil)
    const text = diffText(diffReports(before, after), ["run 1", "run 2"])
    assert.match(text, /Status changes: 1\n {2}Passed -> Failed {2}L\.broke/)
    assert.match(text, /\+50% \(10\.0 s -> 15\.0 s\) {2}L\.slow/)
    const page = diffPage(diff, ["<b>a</b>", "b"])
    assert.doesNotMatch(page, /<script|<img|<b>|onerror=alert\(1\)>/)
    assert.match(page, /&#60;\/table&#62;&#60;script&#62;/)
    assert.match(page, /default-src 'none'/)
})

test("diff compares two results directories and writes its page to a new directory", async t => {
    const dir = await mkdtemp(join(tmpdir(), "election-test-explorer-diff-"))
    t.after(() => rm(dir, {recursive: true, force: true}))
    const lane = tests => ({schemaVersion: 2, name: "Stack lane", status: "passed", durationMs: 1, metadata: {}, errors: [],
        tests: tests.map(entry => ({...entry, tags: [], steps: []}))})
    for (const [name, data] of [["a", before], ["b", after]]) {
        await mkdir(join(dir, name, "stack"), {recursive: true})
        await writeFile(join(dir, name, "stack", "explorer.json"), JSON.stringify(lane(data.tests)))
    }
    const text = await compare(join(dir, "a"), join(dir, "b"), {out: join(dir, "page")})
    assert.match(text, /New tests: 1\n {2}Passed {2}L\.new/)
    assert.match(await readFile(join(dir, "page", "index.html"), "utf8"), /Slower by more than 20% \(1\)/)
    await assert.rejects(compare(join(dir, "a"), join(dir, "b"), {out: join(dir, "page")}), {code: "EEXIST"})
    // A run id goes to the Actions reader.
    const loaded = []
    await compare("123", join(dir, "b"), {loadRun: async (id, collect) => {
        loaded.push(id)
        return collect(join(dir, "a"))
    }})
    assert.deepEqual(loaded, ["123"])
})

test("a test that took 0 ms or was untimed before is slower when it now takes a second or more", () => {
    const a = {tests: [item("L.zero", "passed", 0), item("L.untimed", "failed", null), item("L.quick", "passed", 0),
        item("L.notrun", "not-run", null)]}
    const b = {tests: [item("L.zero", "passed", 4000), item("L.untimed", "failed", 2000), item("L.quick", "passed", 300),
        item("L.notrun", "passed", 9000)]}
    const diff = diffReports(a, b)
    // A test that did not run before has no time to compare: its status change says it.
    assert.deepEqual(diff.slower.map(entry => [entry.id, entry.from, entry.change]), [["L.untimed", null, null], ["L.zero", 0, null]])
    assert.match(diffText(diff, ["a", "b"]), /new time \(untimed -> 2\.0 s\) {2}L\.untimed\n {2}new time \(0 ms -> 4\.0 s\) {2}L\.zero/)
})

test("a test outside the lanes, paths or browser set the other run ran is not run there, not new or removed", () => {
    const run = (name, Lane, Paths) => ({name, metadata: {Lane, ...(Paths ? {Paths} : {})}})
    const story = (id, run, source, tags = []) => ({...item(id, "passed", 10), run, source: "scripts/e2e/robot/battery/" + source, tags})
    // A nightly run of the whole battery against a pull request's narrower run.
    const nightly = {runs: [run("Core lane", "core"), run("Stack lane", "stack"), run("Browser lane", "browser")], tests: [
        story("Core.tally", 0, "tally/a.robot"), story("Core.ballot", 0, "ballot/b.robot"), story("Core.gone", 0, "tally/c.robot"),
        story("Stack.case", 1, "tally/s.robot"),
        story("Browser.pr", 2, "portal/p.robot", ["pr"]), story("Browser.all", 2, "portal/p.robot")]}
    const narrow = {runs: [run("Core lane", "core", "tally,portal/x.robot"), run("Browser lane", "browser")], tests: [
        story("Core.tally", 0, "tally/a.robot"), story("Core.new", 0, "tally/n.robot"), story("Browser.pr", 1, "portal/p.robot", ["pr"])]}
    const diff = diffReports(nightly, narrow)
    assert.deepEqual(diff.removed.map(entry => entry.id), ["Core.gone"])
    assert.deepEqual(diff.notRunAfter.map(entry => entry.id), ["Browser.all", "Core.ballot", "Stack.case"])
    assert.deepEqual(diff.added.map(entry => entry.id), ["Core.new"])
    assert.deepEqual(diff.notRunBefore, [])
    // The other way round, the narrow run's missing tests are the nightly's not-run ones.
    const back = diffReports(narrow, nightly)
    assert.deepEqual(back.notRunBefore.map(entry => entry.id), ["Browser.all", "Core.ballot", "Stack.case"])
    assert.deepEqual(back.added.map(entry => entry.id), ["Core.gone"])
    assert.deepEqual(back.removed.map(entry => entry.id), ["Core.new"])
    const text = diffText(diff, ["nightly", "pr"])
    assert.match(text, /Not run in pr \(outside the lanes, paths or browser set it ran\): 3\n {2}Passed {2}Browser\.all/)
    assert.match(diffPage(diff, ["nightly", "pr"]), /Not run in pr \(3\)/)

    // Older runs record no lane or paths: the suite files their tests came from stand for the paths.
    const older = report => ({...report, runs: report.runs.map(({name}) => ({name, metadata: {}}))})
    const shard = {runs: [{name: "Core lane", metadata: {}}], tests: [story("Core.tally", 0, "tally/a.robot")]}
    const fromOlder = diffReports(older(nightly), shard)
    assert.deepEqual(fromOlder.removed, [])
    assert.deepEqual(fromOlder.notRunAfter.map(entry => entry.id),
        ["Browser.all", "Browser.pr", "Core.ballot", "Core.gone", "Stack.case"])
})

// Review round 4: a CI shard whose paths are suite files (the portal shards) read a suite the
// plan added later as not run before, and a suite it deleted as not run after. Review round 5:
// widening its suite files to their directory filed a new directory as not run, and read a
// sibling shard whose report is missing as run. A lane is whole only when the report holds
// every shard its plan gave it.
const PLAN = "core=core plurality=plurality stack-access=stack stack-tally=stack " +
    "browser-portal-layout=browser browser-portal-voter=browser"
const shardRun = (Shard, Lane, Paths, metadata = {Scope: "full", Plan: PLAN}, run = {complete: true}) =>
    ({name: Lane[0].toUpperCase() + Lane.slice(1) + " lane", ...run, metadata: {Lane, Paths, Shard, ...metadata}})
const sharded = (runs, tests) => ({runs, tests: tests.map(([run, source, name, tags = ["pr"]]) =>
    ({...item("scripts/e2e/robot/battery/" + source + "::" + name, "passed", 10), name, run, tags,
        source: "scripts/e2e/robot/battery/" + source}))})

test("a full run with every planned shard of a lane holds the whole lane, so a new suite or directory is added", () => {
    const stack = metadata => [shardRun("stack-access", "stack", "access", metadata), shardRun("stack-tally", "stack", "tally", metadata)]
    const before = sharded(stack(), [[0, "access/a.robot", "A"], [1, "tally/t.robot", "T"]])
    // The later run's plan gave the new audit directory a shard of its own.
    const later = PLAN + " stack-audit=stack"
    const after = sharded([...stack({Scope: "full", Plan: later}), shardRun("stack-audit", "stack", "audit", {Scope: "full", Plan: later})],
        [[0, "access/a.robot", "A"], [1, "tally/t.robot", "T"], [2, "audit/new.robot", "Brand new"]])
    const diff = diffReports(before, after)
    assert.deepEqual(diff.added.map(entry => entry.name), ["Brand new"])
    assert.deepEqual(diff.notRunBefore, [])
    const back = diffReports(after, before)
    assert.deepEqual(back.removed.map(entry => entry.name), ["Brand new"])
    assert.deepEqual(back.notRunAfter, [])
    // A new suite in a directory both ran is added too.
    const browser = (tests, metadata) => sharded([shardRun("browser-portal-layout", "browser", "portal/ballot-layout.robot", metadata),
        shardRun("browser-portal-voter", "browser", "portal/cast-dialogs.robot", metadata)], tests)
    const one = browser([[0, "portal/ballot-layout.robot", "L"], [1, "portal/cast-dialogs.robot", "A"]])
    const two = browser([[0, "portal/ballot-layout.robot", "L"], [1, "portal/cast-dialogs.robot", "A"], [1, "portal/new.robot", "N"]])
    assert.deepEqual(diffReports(one, two).added.map(entry => entry.name), ["N"])
    // Without the plan (an older full run, or a --paths run) a shard's suite files stand only for themselves.
    const unplanned = browser([[0, "portal/ballot-layout.robot", "L"], [1, "portal/cast-dialogs.robot", "A"]], {Scope: "full"})
    const local = diffReports(unplanned, two)
    assert.deepEqual(local.added, [])
    assert.deepEqual(local.notRunBefore.map(entry => entry.name), ["N"])
})

test("a lane whose planned shard has no report is only the paths its other shards list", () => {
    const both = sharded([shardRun("browser-portal-layout", "browser", "portal/ballot-layout.robot"),
        shardRun("browser-portal-voter", "browser", "portal/cast-dialogs.robot")],
    [[0, "portal/ballot-layout.robot", "L"], [1, "portal/cast-dialogs.robot", "Voter"]])
    // The voter shard's report is missing: its test was not run, not removed.
    const layoutOnly = sharded([shardRun("browser-portal-layout", "browser", "portal/ballot-layout.robot")],
        [[0, "portal/ballot-layout.robot", "L"]])
    const diff = diffReports(both, layoutOnly)
    assert.deepEqual(diff.removed, [])
    assert.deepEqual(diff.notRunAfter.map(entry => entry.name), ["Voter"])
    const back = diffReports(layoutOnly, both)
    assert.deepEqual(back.added, [])
    assert.deepEqual(back.notRunBefore.map(entry => entry.name), ["Voter"])
    // Nor does a full run's shard hold another directory.
    const admin = sharded([shardRun("browser-admin", "browser", "admin", {Scope: "full", Plan: "browser-admin=browser browser-event=browser"})],
        [[0, "admin/a.robot", "Admin"]])
    assert.deepEqual(diffReports(admin, both).notRunBefore.map(entry => entry.name), ["L", "Voter"])
})

// Review round 6: a shard the lane's watchdog stopped, or one whose data is still the live
// file, counted as present, so the cases it never reached read as removed.
test("a shard stopped by a signal or still partial is not present", () => {
    const both = sharded([shardRun("browser-portal-layout", "browser", "portal/ballot-layout.robot"),
        shardRun("browser-portal-voter", "browser", "portal/cast-dialogs.robot")],
    [[0, "portal/ballot-layout.robot", "L"], [1, "portal/cast-dialogs.robot", "Voter"], [1, "portal/cast-dialogs.robot", "Later"]])
    for (const run of [{complete: true, interrupted: true}, {complete: false}]) {
        const stopped = sharded([shardRun("browser-portal-layout", "browser", "portal/ballot-layout.robot"),
            shardRun("browser-portal-voter", "browser", "portal/cast-dialogs.robot", undefined, run)],
        [[0, "portal/ballot-layout.robot", "L"], [1, "portal/cast-dialogs.robot", "Voter"], [1, "portal/new.robot", "New"]])
        const diff = diffReports(both, stopped)
        assert.deepEqual(diff.removed, [], JSON.stringify(run))
        assert.deepEqual(diff.notRunAfter.map(entry => entry.name), ["Later"], JSON.stringify(run))
        // The whole run before it held every shard: a suite only the stopped run has is new.
        assert.deepEqual(diff.added.map(entry => entry.name), ["New"], JSON.stringify(run))
        // The other way, the stopped run is no whole lane: what it lacks was not run before.
        const back = diffReports(stopped, both)
        assert.deepEqual(back.added, [], JSON.stringify(run))
        assert.deepEqual(back.notRunBefore.map(entry => entry.name), ["Later"], JSON.stringify(run))
    }
})

// Review round 7: the plurality lane counted as run whole even when the watchdog stopped it, so
// the benchmark cases it never reached read as removed.
test("a plurality lane a signal stopped did not run the cases it never reached", () => {
    const tests = names => names.map(name => [0, "plurality/benchmarks.robot", name, []])
    const whole = sharded([shardRun("plurality", "plurality", "")], tests(["Load", "Tally 10k", "Tally 100k"]))
    for (const run of [{complete: true, interrupted: true}, {complete: false}]) {
        const stopped = sharded([shardRun("plurality", "plurality", "", undefined, run)], tests(["Load"]))
        const diff = diffReports(whole, stopped)
        assert.deepEqual(diff.removed, [], JSON.stringify(run))
        assert.deepEqual(diff.notRunAfter.map(entry => entry.name), ["Tally 100k", "Tally 10k"], JSON.stringify(run))
        assert.deepEqual(diffReports(stopped, whole).notRunBefore.map(entry => entry.name), ["Tally 100k", "Tally 10k"])
    }
    // A plurality run that finished ran them all: one it lacks is removed.
    const finished = sharded([shardRun("plurality", "plurality", "")], tests(["Load"]))
    assert.deepEqual(diffReports(whole, finished).removed.map(entry => entry.name), ["Tally 100k", "Tally 10k"])
})

test("the plan's shards of a lane are those whose lanes include it", () => {
    assert.deepEqual(plannedShards(PLAN, "stack"), ["stack-access", "stack-tally"])
    assert.deepEqual(plannedShards("both=core,stack other=core", "stack"), ["both"])
    assert.equal(plannedShards("", "stack"), null)
    assert.equal(plannedShards("core=core", "browser"), null)
})
