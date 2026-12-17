// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {diffPage, diffReports, diffText} from "./diff.mjs"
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
