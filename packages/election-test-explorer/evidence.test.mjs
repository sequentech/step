// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {execFileSync} from "node:child_process"
import {once} from "node:events"
import {copyFile, mkdir, mkdtemp, readFile, rm, symlink, truncate, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {fileURLToPath} from "node:url"
import {Script, createContext, runInContext} from "node:vm"
import {readManifest, robotIds, safeName} from "./evidence.mjs"
import {build, classicModule, parseArgs, serve, serveActions, snapshot} from "./index.mjs"

const here = fileURLToPath(new URL(".", import.meta.url))
const fixtures = join(here, "fixtures")
const story = (suite, name, extra = {}) => ({id: suite + "." + name, suite, name, tags: ["lane-stack"], status: "passed",
    steps: [{title: "Given an election", status: "passed"}], ...extra})
const tests = [
    story("Stack lane.Access", "One ballot"),
    story("Stack lane.Access", "Two ballots", {status: "failed", message: "Expected a refusal with InsertFailedExceedsAllowedRevotes; Voter 3's ballot was accepted",
        steps: [{title: "Then the third ballot is refused", status: "failed", steps: [{title: "Cast Ballot", status: "failed"}]}]}),
    story("Stack lane.Tally.Sheets", "Alice wins"),
]
const lane = {schemaVersion: 2, name: "Stack lane", generator: "step-robot", status: "failed", durationMs: 9, metadata: {}, errors: [], tests}
const manifest = (id, name, extra = {}) => ({
    version: 1, test: id, name, reason: "failed",
    files: [{file: "election-event-export.zip", kind: "event-export", label: "Election event export", mediaType: "application/zip"},
        {file: "electoral-log.json", kind: "electoral-log", label: "Electoral log", mediaType: "application/json"}],
    views: [{kind: "admin-event", label: "Event in the admin portal", file: "admin-event.json"},
        {kind: "admin-tally", label: "Tally in the admin portal", file: "admin-tally.json"},
        {kind: "voter-ballot", label: "Ballot in the voting portal", file: "voter-preview.json"}],
    problems: ["tally export: step-cli exited 1"],
    ...extra,
})

// A lane as the runner leaves it: <lane>/explorer/explorer.json and <lane>/evidence/<id>/.
async function fixture(t) {
    const dir = await mkdtemp(join(tmpdir(), "election-test-evidence-"))
    t.after(() => rm(dir, {recursive: true, force: true}))
    await mkdir(join(dir, "stack", "explorer"), {recursive: true})
    await writeFile(join(dir, "stack", "explorer", "explorer.json"), JSON.stringify(lane))
    const evidence = join(dir, "stack", "evidence", "s1-s1-t2")
    await mkdir(evidence, {recursive: true})
    await writeFile(join(evidence, "election-event-export.zip"), "PK\x03\x04 not really a zip")
    await writeFile(join(evidence, "electoral-log.json"), JSON.stringify([{statement: "cast"}]))
    for (const file of ["admin-event.json", "admin-tally.json", "voter-preview.json"]) await copyFile(join(fixtures, file), join(evidence, file))
    await writeFile(join(evidence, "evidence.json"), JSON.stringify(manifest("s1-s1-t2", "Two ballots")))
    return {dir, evidence}
}

const testNamed = (report, name) => report.tests.find(item => item.name === name)

test("Robot's test ids follow the lane's suites and tests in order", () => {
    assert.deepEqual(robotIds(tests), ["s1-s1-t1", "s1-s1-t2", "s1-s2-s1-t1"])
    assert.deepEqual(robotIds([story("Plurality", "Five ballots")]), ["s1-t1"])
})

test("a manifest keeps only known fields and refuses names that are not bare", () => {
    const read = readManifest({...manifest("s1-t1", "A"), secret: "x", files: [{file: "a.zip", kind: "other", label: "A", token: "x"}]}, "s1-t1")
    assert.deepEqual(read.files, [{file: "a.zip", kind: "other", label: "A"}])
    assert.equal(read.secret, undefined)
    assert.deepEqual(Object.keys(read.views[0]), ["kind", "label", "file"])
    for (const [change, problem] of [
        [{version: 2}, /version/],
        [{test: "s1-t9"}, /for test/],
        [{reason: "always"}, /reason/],
        [{name: ""}, /test name/],
        [{files: [{file: "../../etc/passwd", kind: "other", label: "x"}]}, /bare file name/],
        [{files: [{file: "a/b.zip", kind: "other", label: "x"}]}, /bare file name/],
        [{files: [{file: "..", kind: "other", label: "x"}]}, /bare file name/],
        [{files: [{file: "evidence.json", kind: "other", label: "x"}]}, /bare file name/],
        [{files: [{file: "a.zip", kind: "secrets", label: "x"}]}, /unknown kind/],
        [{files: [{file: "a.zip", kind: "other", label: "x"}, {file: "a.zip", kind: "other", label: "y"}]}, /twice/],
        [{files: [{file: "a.zip", kind: "other", label: "x", mediaType: "text/html; charset=x"}]}, /media type/],
        [{views: [{kind: "admin-results", label: "x", file: "a.json"}]}, /unknown kind/],
        [{files: "a.zip"}, /files/],
    ]) {
        assert.throws(() => readManifest(manifest("s1-t1", "A", change), "s1-t1"), problem, JSON.stringify(change))
    }
    assert.ok(safeName("tally-results.zip") && !safeName("a b.zip") && !safeName("x".repeat(121)) && !safeName("..."))
})

test("a test's evidence becomes its downloads and views; a saved report copies them", async t => {
    const {dir} = await fixture(t)
    const report = await snapshot(dir)
    const failed = testNamed(report, "Two ballots")
    assert.deepEqual(failed.files, [
        {label: "Election event export", kind: "event-export", href: "downloads/0/s1-s1-t2/election-event-export.zip", bytes: 21, mediaType: "application/zip"},
        {label: "Electoral log", kind: "electoral-log", href: "downloads/0/s1-s1-t2/electoral-log.json", bytes: 22, mediaType: "application/json"},
    ])
    assert.deepEqual(failed.views.map(view => [view.kind, view.href]), [["admin-event", "downloads/0/s1-s1-t2/admin-event.json"],
        ["admin-tally", "downloads/0/s1-s1-t2/admin-tally.json"], ["voter-ballot", "downloads/0/s1-s1-t2/voter-preview.json"]])
    assert.deepEqual(failed.evidence, {id: "s1-s1-t2", reason: "failed", problems: ["tally export: step-cli exited 1"]})
    assert.equal(failed.views[0].data, undefined, "a live report reads view data on demand")
    assert.equal(testNamed(report, "One ballot").files, undefined)

    const out = join(dir, "saved")
    await build(dir, out, {embeds: join(fixtures, "embeds")})
    const html = await readFile(join(out, "index.html"), "utf8")
    const saved = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    const views = testNamed(saved, "Two ballots").views
    assert.equal(views[0].data.electionEvent.name, "Town council election", "a saved report carries the view data")
    assert.deepEqual(saved.embeds, {voter: true, admin: true})
    assert.equal(await readFile(join(out, "downloads/0/s1-s1-t2/election-event-export.zip"), "utf8"), "PK\x03\x04 not really a zip")
    assert.deepEqual(JSON.parse(await readFile(join(out, "downloads/0/s1-s1-t2/admin-tally.json"), "utf8")),
        JSON.parse(await readFile(join(fixtures, "admin-tally.json"), "utf8")))
    assert.match(await readFile(join(out, "embeds/admin/embed.html"), "utf8"), /sequent\.admin-preview/)
    // The page's script, with its shared modules, is one classic script that parses.
    new Script(html.match(/<script>([\s\S]*?)<\/script>/)[1])
    assert.doesNotMatch(html, /^export /m)

    // Without embeds the page says so through its flags.
    await build(dir, join(dir, "plain"))
    const plain = JSON.parse((await readFile(join(dir, "plain", "index.html"), "utf8")).match(/id="data">([\s\S]*?)<\/script>/)[1])
    assert.deepEqual(plain.embeds, {voter: false, admin: false})
})

test("missing, oversized, linked and malformed evidence is left out and named, never fatal", async t => {
    const {dir, evidence} = await fixture(t)
    await rm(join(evidence, "electoral-log.json"))
    await truncate(join(evidence, "election-event-export.zip"), 25 * 1024 * 1024 + 1)
    await rm(join(evidence, "admin-event.json"))
    await symlink(join(fixtures, "admin-event.json"), join(evidence, "admin-event.json"))
    await writeFile(join(evidence, "voter-preview.json"), "{")
    await writeFile(join(evidence, "admin-tally.json"), JSON.stringify({version: 1, results: "none"}))
    const failed = testNamed(await snapshot(dir), "Two ballots")
    assert.deepEqual(failed.files, [])
    assert.deepEqual(failed.views, [])
    assert.deepEqual(failed.evidence.problems, [
        "tally export: step-cli exited 1",
        "election-event-export.zip is larger than 25 MB; left out",
        "electoral-log.json is listed but missing",
        "admin-event.json is a link or not a regular file; left out",
        "admin-tally.json: it has no results; view left out",
        "voter-preview.json is not valid JSON; view left out",
    ])

    // A manifest that fails its checks leaves the test without evidence, and says why.
    await writeFile(join(evidence, "evidence.json"), JSON.stringify(manifest("s1-s1-t2", "Two ballots", {files: [{file: "../x", kind: "other", label: "x"}]})))
    const refused = testNamed(await snapshot(dir), "Two ballots")
    assert.deepEqual(refused.files, [])
    assert.match(refused.evidence.problems[0], /The evidence was left out: the file name "..\/x" is not a bare file name/)
    await writeFile(join(evidence, "evidence.json"), "{")
    assert.match(testNamed(await snapshot(dir), "Two ballots").evidence.problems[0], /not valid JSON/)

    // A manifest for a test that is not in the lane, or still being written, is ignored.
    await writeFile(join(evidence, "evidence.json"), JSON.stringify(manifest("s1-s1-t2", "Another test")))
    assert.equal(testNamed(await snapshot(dir), "Two ballots").evidence, undefined)
    await rm(join(evidence, "evidence.json"))
    assert.equal(testNamed(await snapshot(dir), "Two ballots").evidence, undefined)

    // A linked evidence folder, or folders that are not test ids, are not followed.
    await rm(join(dir, "stack", "evidence"), {recursive: true})
    const elsewhere = join(dir, "elsewhere")
    await mkdir(join(elsewhere, "s1-s1-t1"), {recursive: true})
    await writeFile(join(elsewhere, "s1-s1-t1", "evidence.json"), JSON.stringify({...manifest("s1-s1-t1", "One ballot"), files: [], views: []}))
    await mkdir(join(dir, "stack", "evidence"))
    await symlink(join(elsewhere, "s1-s1-t1"), join(dir, "stack", "evidence", "s1-s1-t1"))
    await mkdir(join(dir, "stack", "evidence", "..."), {recursive: true})
    const linked = testNamed(await snapshot(dir), "One ballot")
    assert.match(linked.evidence.problems[0], /link/)
    await rm(join(dir, "stack", "evidence"), {recursive: true})
    await symlink(elsewhere, join(dir, "stack", "evidence"))
    assert.equal(testNamed(await snapshot(dir), "One ballot").evidence, undefined)
})

test("ids that disagree with the lane fall back to a unique test name", async t => {
    const {dir, evidence} = await fixture(t)
    const moved = join(dir, "stack", "evidence", "s1-s1-t7")
    await mkdir(moved)
    await writeFile(join(moved, "evidence.json"), JSON.stringify({...manifest("s1-s1-t7", "Alice wins"), files: [], views: [], problems: []}))
    await rm(evidence, {recursive: true})
    const report = await snapshot(dir)
    assert.deepEqual(testNamed(report, "Alice wins").evidence, {id: "s1-s1-t7", reason: "failed", problems: []})
})

test("step-robot's robotId decides, even where names repeat and the order would not", async t => {
    const dir = await mkdtemp(join(tmpdir(), "election-test-evidence-"))
    t.after(() => rm(dir, {recursive: true, force: true}))
    const twins = [story("Stack lane.Access", "Same name", {robotId: "s1-s1-t1"}),
        story("Stack lane.Tally", "Same name", {robotId: "s1-s2-t5"})]
    await mkdir(join(dir, "stack", "explorer"), {recursive: true})
    await writeFile(join(dir, "stack", "explorer", "explorer.json"), JSON.stringify({...lane, tests: twins}))
    const evidence = join(dir, "stack", "evidence", "s1-s2-t5")
    await mkdir(evidence, {recursive: true})
    await writeFile(join(evidence, "evidence.json"), JSON.stringify({...manifest("s1-s2-t5", "Same name"), files: [], views: [], problems: []}))
    const report = await snapshot(dir)
    const [access, tally] = report.tests
    assert.equal(access.evidence, undefined)
    assert.deepEqual(tally.evidence, {id: "s1-s2-t5", reason: "failed", problems: []})
})

test("the live server serves evidence as downloads only, and the embeds it was given", async t => {
    const {dir} = await fixture(t)
    const server = await serve(dir, 0, {embeds: join(fixtures, "embeds")})
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const url = "http://127.0.0.1:" + server.address().port + "/"
    const runs = await (await fetch(url + "runs.json")).json()
    assert.deepEqual(runs.embeds, {voter: true, admin: true})
    const download = await fetch(url + "downloads/0/s1-s1-t2/admin-event.json")
    assert.equal(download.status, 200)
    assert.equal(download.headers.get("content-type"), "application/octet-stream")
    assert.equal(download.headers.get("content-disposition"), 'attachment; filename="admin-event.json"')
    assert.match(download.headers.get("content-security-policy"), /sandbox/)
    assert.equal((await download.json()).version, 1)
    for (const path of ["downloads/0/s1-s1-t2/evidence.json", "downloads/0/s1-s1-t1/admin-event.json", "downloads/1/s1-s1-t2/admin-event.json",
        "downloads/0/s1-s1-t2/..%2F..%2Fexplorer%2Fexplorer.json", "downloads/0/s1-s1-t2/", "stack/evidence/s1-s1-t2/admin-event.json",
        "embeds/voter/other.html", "embeds/../index.mjs"]) {
        assert.equal((await fetch(url + path)).status, 404, path)
    }
    const embed = await fetch(url + "embeds/admin/embed.html")
    assert.equal(embed.headers.get("content-type"), "text/html; charset=utf-8")
    assert.match(await embed.text(), /sequent\.admin-preview/)
    assert.equal((await fetch(url + "downloads/0/s1-s1-t2/admin-event.json", {method: "POST"})).status, 405)
})

test("an Actions run served locally keeps its portal views in the page", async t => {
    const {dir} = await fixture(t)
    const server = await serveActions("1", 0, {loadRun: (id, collect) => collect(dir)})
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const html = await (await fetch("http://127.0.0.1:" + server.address().port + "/")).text()
    const report = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    // A saved report does not poll, so its views must not depend on a fetch.
    const views = testNamed(report, "Two ballots").views
    assert.equal(views.length, 3)
    for (const view of views) assert.notEqual(view.data, undefined, view.kind)
    assert.equal(views[0].data.version, 1)
})

test("the --embeds option must name a folder with an embed", async t => {
    const {dir} = await fixture(t)
    await assert.rejects(serve(dir, 0, {embeds: dir}), /No voter\/embed.html or admin\/embed.html/)
    assert.deepEqual(parseArgs(["export", "a", "b", "--embeds", "e"]), {args: ["export", "a", "b"], options: {embeds: "e"}})
    assert.deepEqual(parseArgs(["actions", "1", "--out", "o"]), {args: ["actions", "1"], options: {out: "o"}})
    assert.throws(() => parseArgs(["serve", "a", "--embeds"]), /Usage/)
    assert.throws(() => parseArgs(["serve", "a", "--other", "x"]), /Usage/)
})

test("the shared modules run in the page as classic scripts", async () => {
    const context = createContext({})
    for (const [name, file] of [["Search", "search.mjs"], ["Interpret", "interpret.mjs"], ["Views", "views.mjs"]]) {
        runInContext(classicModule(name, await readFile(join(here, file), "utf8")) + "\nglobalThis." + name + " = " + name, context)
    }
    assert.equal(runInContext("Interpret.interpret('Test timeout 10 minutes exceeded.').id", context), "robot-timeout")
    assert.equal(runInContext("Search.parseQuery('tag:a b').tags[0]", context), "a")
    assert.equal(runInContext("Views.embedFor('admin-event').name", context), "admin")
    assert.throws(() => classicModule("X", 'import {a} from "./a.mjs"\nexport const b = 1'))
})

const hasZip = (() => {
    try {
        for (const tool of ["zip", "unzip"]) execFileSync(tool, ["-v"], {stdio: "ignore"})
        return true
    } catch {
        return false
    }
})()

test("an Actions artifact brings its evidence back, checked again", {skip: !hasZip && "needs zip and unzip"}, async t => {
    const {unpack} = await import("./actions.mjs")
    const {dir} = await fixture(t)
    const original = testNamed(await snapshot(dir), "Two ballots")
    const out = join(dir, "saved")
    await build(dir, out)
    const archive = join(dir, "artifact.zip")
    execFileSync("zip", ["-qr", archive, "index.html", "downloads"], {cwd: out})
    const work = join(dir, "work")
    await mkdir(work)
    await unpack(archive, work, "artifact-0")
    const loaded = testNamed(await snapshot(work), "Two ballots")
    assert.deepEqual(loaded.files, original.files)
    assert.deepEqual(loaded.views, original.views)
    assert.deepEqual(loaded.evidence, original.evidence)
    // A tampered href never leaves its test's folder.
    const html = join(out, "index.html")
    await writeFile(html, (await readFile(html, "utf8")).replace("downloads/0/s1-s1-t2/electoral-log.json", "downloads/0/s1-s1-t2/../../../x"))
    execFileSync("zip", ["-qr", join(dir, "bad.zip"), "index.html", "downloads"], {cwd: out})
    await mkdir(join(dir, "work2"))
    await assert.rejects(unpack(join(dir, "bad.zip"), join(dir, "work2"), "artifact-0"), /Invalid Explorer evidence/)
})
