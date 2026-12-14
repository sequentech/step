// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {execFileSync} from "node:child_process"
import {once} from "node:events"
import {mkdir, mkdtemp, readFile, rm, symlink, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {fileURLToPath} from "node:url"
import {Script} from "node:vm"
import {build, serve, snapshot} from "./index.mjs"

const cli = fileURLToPath(new URL("index.mjs", import.meta.url))
const base = {
    schemaVersion: 1,
    caseId: "plurality-five-ballot",
    title: "Five ballots elect two council members",
    status: "passed",
    steps: [{title: "Tally", status: "passed"}],
    buildSha: "a".repeat(40),
    artifacts: [{path: "tally-summary.json"}],
}
const tally = {
    turnout: {eligible: 1000, total_votes: 5, total_valid_votes: 5, total_blank_votes: 0, total_invalid_votes: 0},
    candidate_totals: {Alice: 4, Bob: 3, Carol: 1},
    elected_candidates: ["Alice", "Bob"],
}
async function fixture(t) {
    const dir = await mkdtemp(join(tmpdir(), "election-test-explorer-"))
    t.after(() => rm(dir, {recursive: true, force: true}))
    await writeFile(join(dir, "run.json"), JSON.stringify(base))
    await writeFile(join(dir, "tally-summary.json"), JSON.stringify(tally))
    return dir
}

test("the Actions CLI embeds usable, read-only results in one offline file", async t => {
    const dir = await fixture(t)
    const out = join(dir, "artifact")
    execFileSync(process.execPath, [cli, "export", dir, out])
    const html = await readFile(join(out, "index.html"), "utf8")
    const [row] = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    assert.equal(row.sha, base.buildSha)
    assert.equal(row.caseId, base.caseId)
    assert.deepEqual(row.tally, tally)
    assert.doesNotMatch(html, /<(?:link|script) [^>]*(?:src|href)=/)
    new Script(html.match(/<script>([\s\S]*?)<\/script>/)[1])
    await assert.rejects(build(dir, out), {code: "EEXIST"})
})

test("failed steps survive, markup is inert, unknown data and paths stay out", async t => {
    const dir = await fixture(t)
    const out = join(dir, "artifact")
    const failure = {
        ...base, status: "failed", title: "</script><img src=x>",
        steps: [{title: "Tally", status: "failed", detail: "Unexpected total", logs: "private"}],
        artifacts: [{path: "../private"}, {path: "/etc/passwd"}],
    }
    await writeFile(join(dir, "run.json"), JSON.stringify(failure))
    await build(dir, out)
    const html = await readFile(join(out, "index.html"), "utf8")
    assert.match(html, /"status":"failed"/)
    assert.match(html, /Unexpected total/)
    assert.doesNotMatch(html, /<img|private|\/etc\/passwd|candidate_totals":/)
})

test("invalid, inconsistent, linked or duplicate cases cannot become green", async t => {
    const dir = await fixture(t)
    const path = join(dir, "run.json")
    for (const value of [{...base, schemaVersion: 2}, {...base, steps: [{title: "Tally", status: "failed"}]}]) {
        await writeFile(path, JSON.stringify(value))
        await assert.rejects(snapshot(dir))
    }
    await writeFile(path, JSON.stringify(base))
    await rm(join(dir, "tally-summary.json"))
    await symlink(path, join(dir, "tally-summary.json"))
    await assert.rejects(snapshot(dir))
    await rm(path)
    await assert.rejects(build(dir, join(dir, "empty")))
    for (const folder of ["a", "b"]) {
        await mkdir(join(dir, folder))
        await writeFile(join(dir, folder, "run.json"), JSON.stringify({...base, artifacts: []}))
    }
    await assert.rejects(snapshot(dir))
})

test("local server only serves the viewer and current snapshot, with no write API", async t => {
    const dir = await fixture(t)
    const server = await serve(dir, 0)
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const address = server.address()
    assert.equal(address.address, "127.0.0.1")
    const url = "http://127.0.0.1:" + address.port
    assert.match(await (await fetch(url)).text(), /id="data">null</)
    const getRows = async () => (await fetch(url + "/runs.json")).json()
    assert.deepEqual((await getRows())[0].tally, tally)
    await writeFile(join(dir, "run.json"), JSON.stringify({
        ...base, status: "running", steps: [{title: "Tally", status: "running"}], artifacts: [],
    }))
    assert.equal((await getRows())[0].status, "running")
    assert.equal((await fetch(url + "/run.json")).status, 404)
    assert.equal((await fetch(url + "/runs.json", {method: "POST"})).status, 405)
    await writeFile(join(dir, "run.json"), "{")
    assert.equal((await fetch(url + "/runs.json")).status, 503)
})
