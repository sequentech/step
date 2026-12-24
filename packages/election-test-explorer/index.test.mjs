// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {execFile, execFileSync} from "node:child_process"
import {once} from "node:events"
import {get} from "node:http"
import {mkdir, mkdtemp, readFile, rm, symlink, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {hasTools, needs, requireTool} from "./test-support.mjs"
import {fileURLToPath} from "node:url"
import {Script} from "node:vm"
import {build, serve, snapshot, viewerUrl} from "./index.mjs"

const cli = fileURLToPath(new URL("index.mjs", import.meta.url))
const story = {
    id: "Core lane.Ballot.Bo marks Mayor invalid",
    suite: "Core lane.Ballot",
    name: "Bo marks Mayor invalid",
    source: "scripts/e2e/robot/battery/ballot/ballot-meaning.robot",
    line: 14,
    tags: ["lane-core"],
    status: "passed",
    durationMs: 400,
    steps: [
        {title: "Given the Town Hall ballot", args: ["Mayor"], status: "passed", durationMs: 250,
            steps: [{title: "Inner", kind: "SETUP", status: "passed"}]},
        {title: "Then the screen requires a change", status: "passed"},
    ],
}
const lane0 = {
    schemaVersion: 2,
    generator: "step-robot 0.1.0 (Rust)",
    generated: "2026-12-15T10:00:00.000000",
    name: "Core lane",
    status: "passed",
    durationMs: 500,
    metadata: {"Background seed": "1"},
    errors: [],
    tests: [story],
}

const lane = lane0

async function fixture(t, data = lane) {
    const dir = await mkdtemp(join(tmpdir(), "election-test-explorer-"))
    t.after(() => rm(dir, {recursive: true, force: true}))
    await mkdir(join(dir, "core"))
    await writeFile(join(dir, "core", "explorer.json"), JSON.stringify(data))
    return dir
}

const embedded = html => JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])

test("the export embeds every lane's stories in one offline, script-free file", async t => {
    const dir = await fixture(t)
    await mkdir(join(dir, "stack"))
    await writeFile(join(dir, "stack", "explorer.json"), JSON.stringify({
        ...lane, name: "Stack lane", tests: [{...story, id: "Stack lane.Tally.T", suite: "Stack lane.Tally", status: "failed",
            message: "Expected 4 votes", steps: [{title: "Then Alice has 4 votes", status: "failed", message: "Expected 4 votes"}]}],
    }))
    const out = join(dir, "artifact")
    execFileSync(process.execPath, [cli, "export", dir, out])
    const html = await readFile(join(out, "index.html"), "utf8")
    const report = embedded(html)
    assert.deepEqual(report.runs.map(run => [run.name, run.status, run.counts.passed, run.counts.failed]),
        [["Core lane", "passed", 1, 0], ["Stack lane", "passed", 0, 1]])
    assert.equal(report.tests[0].steps[0].args[0], "Mayor")
    assert.equal(report.tests[0].steps[0].steps[0].kind, "SETUP")
    assert.equal(report.tests[1].run, 1)
    assert.doesNotMatch(html, /<(?:link|script) [^>]*(?:src|href)=/)
    new Script(html.match(/<script>([\s\S]*?)<\/script>/)[1])
    await assert.rejects(build(dir, out), {code: "EEXIST"})
})

test("markup is inert and unknown fields never reach the page", async t => {
    const dir = await fixture(t, {
        ...lane, secret: "private-run",
        tests: [{...story, name: "</script><img src=x>", rawResponse: "private-response",
            steps: [{...story.steps[1], logs: "private-log", status: "failed", message: "boom"}], status: "failed"}],
    })
    const out = join(dir, "artifact")
    await build(dir, out)
    const html = await readFile(join(out, "index.html"), "utf8")
    const report = embedded(html)
    assert.equal(report.tests[0].name, "</script><img src=x>")
    assert.deepEqual(report.tests[0].steps, [{title: "Then the screen requires a change", status: "failed", message: "boom"}])
    assert.doesNotMatch(html, /<img|private-/)
})

test("invalid, linked, escaping or duplicate results are refused", async t => {
    const dir = await fixture(t)
    const path = join(dir, "core", "explorer.json")
    for (const value of [
        {...lane, schemaVersion: 1},
        {...lane, status: "green"},
        {...lane, tests: [{...story, status: "ok"}]},
        {...lane, tests: [{...story, source: "../../etc/passwd"}]},
        {...lane, tests: [{...story, steps: [{title: {raw: 1}, status: "passed"}]}]},
        {...lane, tests: [story, story]},
    ]) {
        await writeFile(path, JSON.stringify(value))
        await assert.rejects(snapshot(dir), /Invalid or unsupported/)
    }
    await writeFile(path, "{")
    await assert.rejects(snapshot(dir), /Invalid election test JSON/)
    await rm(path)
    await writeFile(join(dir, "elsewhere.json"), JSON.stringify(lane))
    await symlink(join(dir, "elsewhere.json"), path)
    await assert.rejects(snapshot(dir))
    await rm(path)
    await assert.rejects(build(dir, join(dir, "empty")))
    await mkdir(join(dir, "again"))
    await writeFile(path, JSON.stringify(lane))
    await writeFile(join(dir, "again", "explorer.json"), JSON.stringify(lane))
    await assert.rejects(snapshot(dir))
})

test("CI shards that run lanes of the same name are labelled by shard", async t => {
    const dir = await fixture(t)
    await rm(join(dir, "core"), {recursive: true})
    // Shard artifacts may carry the branch: robot-election-10-1-shard-core-tally.
    for (const [artifact, shard, name] of [["robot-election-shard-", "core-ballot", "Ballot"],
        ["robot-election-10-1-shard-", "core-tally", "Tally"]]) {
        const lane = join(dir, artifact + shard, "robot", "core", "explorer")
        await mkdir(lane, {recursive: true})
        await writeFile(join(lane, "explorer.json"), JSON.stringify({...lane0, tests: [{...story,
            id: "Core lane." + name + ".T", suite: "Core lane." + name}]}))
    }
    const report = await snapshot(dir)
    assert.deepEqual(report.runs.map(run => run.label).sort(), ["core-ballot · Core lane", "core-tally · Core lane"])
    assert.equal(report.tests.length, 2)
})

test("a running lane shows its finished tests and ignores a half-written line", async t => {
    const dir = await fixture(t)
    await rm(join(dir, "core", "explorer.json"))
    const header = {schemaVersion: 2, kind: "run", name: "Core lane", generator: "step-robot 0.1.0 (Rust)", metadata: {}}
    await writeFile(join(dir, "core", "explorer.jsonl"),
        JSON.stringify(header) + "\n" + JSON.stringify({...story, kind: "test"}) + "\n" + '{"kind":"test","id":"Core')
    const report = await snapshot(dir)
    assert.equal(report.runs[0].status, "running")
    assert.equal(report.runs[0].complete, false)
    assert.deepEqual(report.tests.map(test => test.id), [story.id])
    // A finished lane's explorer.json wins over a stale live file.
    await writeFile(join(dir, "core", "explorer.json"), JSON.stringify(lane))
    assert.equal((await snapshot(dir)).runs[0].status, "passed")
    assert.equal((await snapshot(dir)).runs[0].interrupted, undefined)
    // Review round 6: a lane a signal stopped (its watchdog) is marked, for the diff.
    await writeFile(join(dir, "core", "explorer.json"), JSON.stringify({...lane, interrupted: true}))
    assert.equal((await snapshot(dir)).runs[0].interrupted, true)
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
    const read = async () => (await fetch(url + "/runs.json")).json()
    assert.equal((await read()).tests[0].id, story.id)
    await writeFile(join(dir, "core", "explorer.json"), JSON.stringify({...lane, tests: [{...story, status: "failed"}]}))
    assert.equal((await read()).tests[0].status, "failed")
    assert.equal((await fetch(url + "/core/explorer.json")).status, 404)
    assert.equal((await fetch(url + "/runs.json", {method: "POST"})).status, 405)
    await writeFile(join(dir, "core", "explorer.json"), "{")
    assert.equal((await fetch(url + "/runs.json")).status, 503)
})

test("a Codespaces-style forwarded host can read the viewer on the private listener", async t => {
    const dir = await fixture(t)
    const hostName = "council-test"
    const forwardDomain = "app.github.dev"
    for (const [key, value] of Object.entries({
        CODESPACE_NAME: hostName,
        GITHUB_CODESPACES_PORT_FORWARDING_DOMAIN: forwardDomain,
    })) {
        const previous = process.env[key]
        process.env[key] = value
        t.after(() => {
            if (previous === undefined) delete process.env[key]
            else process.env[key] = previous
        })
    }
    const server = await serve(dir, 0)
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const port = server.address().port
    assert.equal(viewerUrl(port), "https://council-test-" + port + ".app.github.dev")
    const read = host => new Promise((resolve, reject) => {
        get({hostname: "127.0.0.1", port, headers: {host}}, response => {
            response.resume()
            resolve(response.statusCode)
        }).on("error", reject)
    })
    assert.equal(await read(hostName + "-" + port + "." + forwardDomain), 200)
    assert.equal(await read("other-" + port + "." + forwardDomain), 403)
})

function pngChunk(name, contents = Buffer.alloc(0)) {
    const header = Buffer.alloc(8)
    header.writeUInt32BE(contents.length)
    header.write(name, 4)
    return Buffer.concat([header, contents, Buffer.alloc(4)])
}

function ballotPng(extra = Buffer.alloc(0)) {
    // Structural fixture only; step-record-pc08 separately verifies Chromium PNG CRCs.
    const header = Buffer.alloc(13)
    header.writeUInt32BE(120)
    header.writeUInt32BE(180, 4)
    return Buffer.concat([
        Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
        pngChunk("IHDR", header), extra, pngChunk("IDAT", Buffer.from([1])), pngChunk("IEND"),
    ])
}

const pc08 = {
    schemaVersion: 1, caseId: "pc08-voting-portal-ballot", title: "PC-08 voting portal", status: "passed",
    steps: [{title: "Capture the unmarked ballot", status: "passed"}], buildSha: "a".repeat(40),
    artifacts: [{path: "ballot-screen.png", kind: "png"}],
}

test("the PC-08 capture is an offline preview and an exact read-only live route", async t => {
    const dir = await fixture(t)
    await mkdir(join(dir, "pc08"))
    const image = ballotPng()
    await writeFile(join(dir, "pc08", "run.json"), JSON.stringify(pc08))
    await writeFile(join(dir, "pc08", "ballot-screen.png"), image)

    const out = join(dir, "artifact")
    await build(dir, out)
    const report = embedded(await readFile(join(out, "index.html"), "utf8"))
    const capture = report.tests.find(item => item.id === "pc08-voting-portal-ballot")
    assert.equal(capture.preview.label, "Actual browser capture")
    assert.equal(capture.preview.dataUrl, "data:image/png;base64," + image.toString("base64"))
    assert.deepEqual(await readFile(join(out, "downloads", "ballot-screen.png")), image)

    const server = await serve(dir, 0)
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const url = "http://127.0.0.1:" + server.address().port + "/downloads/ballot-screen.png"
    const response = await fetch(url)
    assert.equal(response.headers.get("content-type"), "image/png")
    assert.match(response.headers.get("content-disposition"), /^inline;/)
    assert.deepEqual(Buffer.from(await response.arrayBuffer()), image)

    await writeFile(join(dir, "pc08", "run.json"), JSON.stringify({...pc08, caseId: "unrelated-case"}))
    assert.equal((await fetch(url)).status, 503)
    await writeFile(join(dir, "pc08", "run.json"), JSON.stringify(pc08))
    await writeFile(join(dir, "pc08", "ballot-screen.png"), ballotPng(pngChunk("tEXt", Buffer.from("private"))))
    assert.equal((await fetch(url)).status, 503)
})

const hasZip = hasTools("zip", "unzip")

test("the Actions reader trusts only validated data and known files, never remote scripts", {skip: needs(hasZip, "zip and unzip")}, async t => {
    requireTool(hasZip, "zip and unzip")
    const {unpack, loadRun, ARTIFACTS} = await import("./actions.mjs")
    await assert.rejects(loadRun("../other", snapshot), /numeric/)
    assert.ok(ARTIFACTS.test("election-test-explorer-battery-ovcs"))
    assert.ok(!ARTIFACTS.test("robot-results-core"))
    const dir = await fixture(t)
    await mkdir(join(dir, "pc08"))
    await writeFile(join(dir, "pc08", "run.json"), JSON.stringify(pc08))
    await writeFile(join(dir, "pc08", "ballot-screen.png"), ballotPng())
    const out = join(dir, "saved")
    const work = join(dir, "scratch")
    await mkdir(work)
    await build(dir, out)
    const expected = await snapshot(dir)
    const html = join(out, "index.html")
    await writeFile(html, (await readFile(html, "utf8")) + "<script>throw Error('injected')</script>")
    await writeFile(join(out, "extra.txt"), "not served")
    const archive = join(dir, "test.zip")
    execFileSync("zip", ["-qr", archive, "index.html", "downloads", "extra.txt"], {cwd: out})
    await unpack(archive, work, "artifact-0")
    const loaded = await snapshot(work)
    assert.deepEqual(loaded.tests.map(item => [item.id, item.status, item.steps.length]),
        expected.tests.map(item => [item.id, item.status, item.steps.length]))
    assert.deepEqual(loaded.tests[0].steps, expected.tests[0].steps)
    await assert.rejects(readFile(join(work, "extra.txt")), {code: "ENOENT"})
    const trusted = join(dir, "local")
    await build(work, trusted)
    assert.doesNotMatch(await readFile(join(trusted, "index.html"), "utf8"), /injected/)
})

test("the Actions reader pages through the artifacts, keeps the saved notes and never shows this checkout's families as the run's",
    {skip: needs(hasZip, "zip and unzip")}, async t => {
        requireTool(hasZip, "zip and unzip")
        const {loadRun} = await import("./actions.mjs")
        const dir = await fixture(t)
        const out = join(dir, "saved")
        await build(dir, out)
        // An older artifact: notes saved with it, and no families.
        const html = join(out, "index.html")
        const page = await readFile(html, "utf8")
        const data = /<script type="application\/json" id="data">([^<]+)<\/script>/.exec(page)[1]
        const saved = JSON.parse(data)
        saved.problems = ["coverage/row-states.json: the run's own note", 5]
        delete saved.families
        await writeFile(html, page.replace(data, () => JSON.stringify(saved).replaceAll("<", "\\u003c")))
        const archive = join(dir, "artifact.zip")
        execFileSync("zip", ["-qr", archive, "index.html"], {cwd: out})
        const zip = await readFile(archive)
        const digest = "sha256:" + (await import("node:crypto")).createHash("sha256").update(zip).digest("hex")
        // gh answers from files: the artifact list's two pages, the run and the archive.
        const gh = join(dir, "gh-answers")
        await mkdir(gh)
        const others = Array.from({length: 100}, (_, index) => ({id: index + 1, name: "robot-election-shard-" + index, expired: false}))
        await writeFile(join(gh, "page-1"), JSON.stringify({total_count: 101, artifacts: others}))
        await writeFile(join(gh, "page-2"), JSON.stringify({total_count: 101, artifacts: [{id: 500, name: "election-test-explorer-battery-ovcs",
            expired: false, size_in_bytes: zip.length, digest}]}))
        await writeFile(join(gh, "run"), JSON.stringify({head_sha: "a".repeat(40)}))
        await writeFile(join(gh, "zip"), zip)
        const bin = join(dir, "fake-bin")
        await mkdir(bin)
        await writeFile(join(bin, "gh"), `#!${process.execPath}
const {readFileSync} = require("node:fs")
const path = process.argv.at(-1)
const answer = /artifacts\\?per_page=100&page=(\\d+)$/.exec(path)?.[1]
const file = answer ? "page-" + answer : path.endsWith("/zip") ? "zip" : "run"
process.stdout.write(readFileSync(${JSON.stringify(gh)} + "/" + file))
`, {mode: 0o755})
        const path = process.env.PATH
        process.env.PATH = bin + ":" + path
        t.after(() => { process.env.PATH = path })
        const {collectReport} = await import("./index.mjs")
        const {report} = await loadRun("77", collectReport)
        assert.equal(report.tests[0].id, story.id)
        assert.ok(report.problems.includes("election-test-explorer-battery-ovcs: coverage/row-states.json: the run's own note"),
            report.problems.join("\n"))
        assert.ok(!report.problems.some(problem => problem.endsWith(": 5")))
        assert.equal(report.families, undefined)
        assert.ok(report.problems.includes("The saved report has no battery family designs, so none are shown"))
        // A local run still reads this checkout's families.
        assert.ok((await snapshot(dir)).families?.length)
    })

test("the actions command reaches the Actions reader instead of deadlocking on an import cycle", async () => {
    // index.mjs loads actions.mjs during its own top-level await; a cycle exits 13 with no output.
    for (const args of [["actions", "not-a-run"], ["actions", "not-a-run", "--out", join(tmpdir(), "never-written")]]) {
        const {code, stderr} = await new Promise(resolve => {
            execFile(process.execPath, [cli, ...args], {timeout: 30000}, (error, _stdout, stderr) =>
                resolve({code: error ? error.code : 0, stderr}))
        })
        assert.notEqual(code, 13, args.join(" "))
        assert.equal(code, 1, args.join(" "))
        assert.match(stderr, /Use a numeric Actions run ID/)
    }
})

test("a lane that names itself the Voting Portal capture is still validated", async t => {
    const named = {...lane0, name: "Voting Portal capture", tests: [{...story,
        files: [{href: "javascript:alert(1)", label: "x"}], views: [{href: "https://elsewhere/x", kind: "admin-event"}],
        evidence: {id: "s1-t1"}, preview: {path: "javascript:alert(1)"}, unknown: "dropped"}]}
    const report = await snapshot(await fixture(t, named))
    const [test] = report.tests
    assert.equal(test.name, story.name)
    for (const field of ["files", "views", "evidence", "preview", "unknown"]) assert.equal(test[field], undefined, field)
    assert.doesNotMatch(JSON.stringify(report), /javascript:|elsewhere/)
    // Invalid tests are refused as any lane's are, never passed through raw.
    await assert.rejects(snapshot(await fixture(t, {...named, tests: [{...story, steps: "none"}]})), /Invalid or unsupported/)
})
