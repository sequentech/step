// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {strict as assert} from "node:assert"
import {execFileSync} from "node:child_process"
import {once} from "node:events"
import {get} from "node:http"
import {link, mkdir, mkdtemp, readFile, rename, rm, symlink, writeFile} from "node:fs/promises"
import {tmpdir} from "node:os"
import {join} from "node:path"
import {test} from "node:test"
import {fileURLToPath} from "node:url"
import {Script} from "node:vm"
import {build, serve, snapshot, viewerUrl} from "./index.mjs"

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
    const diagnostic = {
        title: "Cast five distinct ballots and verify voter receipts",
        status: "failed",
        detail: "Ballot 2 of 5: receipt signature",
        expected: "64 bytes and not all zero",
        actual: "JSON string",
    }
    const failure = {
        ...base, status: "failed", title: "</script><img src=x>",
        steps: [{...diagnostic, logs: "private-log", rawReceipt: "private-receipt",
            signature: "private-signature", request: {cookie: "private-cookie"}}],
        artifacts: [{path: "../private"}, {path: "/etc/passwd"}],
    }
    await writeFile(join(dir, "run.json"), JSON.stringify(failure))
    assert.deepEqual((await snapshot(dir))[0].steps, [{...diagnostic, durationMs: undefined}])
    await build(dir, out)
    const html = await readFile(join(out, "index.html"), "utf8")
    const [row] = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    assert.equal(row.status, "failed")
    assert.deepEqual(row.steps, [diagnostic])
    assert.doesNotMatch(html, /<img|private-|rawReceipt|\/etc\/passwd|candidate_totals":/)
    await writeFile(join(dir, "run.json"), JSON.stringify({
        ...failure, steps: [{...diagnostic, actual: {raw: "not safe display text"}}],
    }))
    await assert.rejects(snapshot(dir), /Invalid or unsupported/)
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

const setup = (await readFile(new URL("council-setup.json", import.meta.url), "utf8"))
    .replaceAll("{{tag}}", "123456789abc")
const productReport = Buffer.from("<!doctype html>\r\n<html><title>Electoral Results</title><h1>City council</h1>Alice 4, Bob 3, Carol 1</html>")
const attachments = [{path: "election-setup.json"}, {path: "tally-report.html"}]

async function addDownloads(dir, manifest = {}) {
    await writeFile(join(dir, "run.json"), JSON.stringify({
        ...base, artifacts: [...base.artifacts, ...attachments, {path: "realm-export.json"}],
        ...manifest,
    }))
    await writeFile(join(dir, "election-setup.json"), setup)
    await writeFile(join(dir, "tally-report.html"), productReport)
    await writeFile(join(dir, "realm-export.json"), '{"users":[{"password":"refuse"}]}')
}

test("offline export preserves approved file bytes without re-rendering original reports", async t => {
    const dir = await fixture(t)
    await addDownloads(dir)
    const out = join(dir, "artifact")
    execFileSync(process.execPath, [cli, "export", dir, out])
    assert.deepEqual(await readFile(join(out, "downloads", "tally-report.html")), productReport)
    assert.equal(await readFile(join(out, "downloads", "election-setup.json"), "utf8"), setup)
    const html = await readFile(join(out, "index.html"), "utf8")
    const [row] = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    assert.deepEqual(row.setup, {
        event: "Council election 123456789abc", election: "City council", district: "Council district",
        channels: ["online"], revotes: 1, contest: "Council seats", seats: 2,
        method: "plurality-at-large", min: 1, max: 2, candidates: ["Alice", "Bob", "Carol"],
    })
    assert.deepEqual(row.downloads.map(file => file.name), ["election-setup.json", "tally-report.html"])
    assert.doesNotMatch(html, /Alice 4, Bob 3, Carol 1|realm-export/)
    await assert.rejects(readFile(join(out, "downloads", "realm-export.json")), {code: "ENOENT"})
})

test("only a passing synthetic scenario can publish its declared files", async t => {
    const dir = await fixture(t)
    await addDownloads(dir, {caseId: "another-case"})
    assert.equal((await snapshot(dir))[0].downloads, undefined)
    await addDownloads(dir, {status: "failed", steps: [{title: "Tally", status: "failed"}], artifacts: attachments})
    assert.equal((await snapshot(dir))[0].downloads, undefined)
    await addDownloads(dir)
    await writeFile(join(dir, "election-setup.json"), JSON.stringify({
        ...JSON.parse(setup), keycloak_event_realm: {clients: [{secret: "private"}]},
    }))
    await assert.rejects(snapshot(dir))
    await writeFile(join(dir, "election-setup.json"), JSON.stringify({
        ...JSON.parse(setup), contests: [{counting_algorithm: "plurality-at-large", "api-key": "refuse"}],
    }))
    await assert.rejects(snapshot(dir))
    await addDownloads(dir)
    await rm(join(dir, "tally-report.html"))
    await link(join(dir, "run.json"), join(dir, "tally-report.html"))
    await assert.rejects(snapshot(dir))
    await rm(join(dir, "tally-report.html"))
    await symlink(join(dir, "run.json"), join(dir, "tally-report.html"))
    await assert.rejects(snapshot(dir))
})

test("only the exact synthetic demo bytes are portable", async t => {
    const dir = await fixture(t)
    await addDownloads(dir)
    for (const invalid of [
        setup.replace("{", '{"notes":"unexpected",'),
        setup.replace("{", '{"keycloak_event_realm":{"secret":"sensitive"},'),
        setup.replace("Council election 123456789abc", "Council election 000000000000"),
        setup.replace('"max_votes": 2', '"max_votes": 3'),
        "\ufeff" + setup,
    ]) {
        await writeFile(join(dir, "election-setup.json"), invalid)
        await assert.rejects(snapshot(dir))
    }
})

test("live HTML is an attachment, not same-origin application content", async t => {
    const dir = await fixture(t)
    await addDownloads(dir)
    const server = await serve(dir, 0)
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const url = "http://127.0.0.1:" + server.address().port
    const response = await fetch(url + "/downloads/tally-report.html")
    assert.equal(response.status, 200)
    assert.match(response.headers.get("content-disposition"), /^attachment;/)
    assert.equal(response.headers.get("content-security-policy"), "sandbox; default-src 'none'")
    assert.deepEqual(Buffer.from(await response.arrayBuffer()), productReport)
    assert.equal((await fetch(url + "/downloads/realm-export.json")).status, 404)
    assert.equal((await fetch(url + "/downloads/tally-report.html?raw=1")).status, 404)
    assert.equal((await fetch(url + "/downloads/tally-report.html", {method: "POST"})).status, 405)
    await addDownloads(dir, {artifacts: []})
    assert.equal((await fetch(url + "/downloads/tally-report.html")).status, 404)
})

test("a Codespaces-style forwarded host can read the viewer on the private listener", async t => {
    const dir = await fixture(t)
    const hostName = "council-test"
    const forwardDomain = "app.github.dev"
    const envKeys = {
        CODESPACE_NAME: hostName,
        GITHUB_CODESPACES_PORT_FORWARDING_DOMAIN: forwardDomain,
    }
    for (const [key, value] of Object.entries(envKeys)) {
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

function ballotPngChunk(name, contents = Buffer.alloc(0)) {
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
        ballotPngChunk("IHDR", header),
        extra,
        ballotPngChunk("IDAT", Buffer.from([1])),
        ballotPngChunk("IEND"),
    ])
}

test("ballot image is an offline preview and an exact read-only live route", async t => {
    const dir = await fixture(t)
    const pc08 = {
        ...base, caseId: "pc08-voting-portal-ballot", title: "PC-08 voting portal",
        artifacts: [{path: "ballot-screen.png", kind: "png"}],
    }
    const image = ballotPng()
    await writeFile(join(dir, "run.json"), JSON.stringify(pc08))
    await writeFile(join(dir, "ballot-screen.png"), image)

    const out = join(dir, "artifact")
    await build(dir, out)
    const html = await readFile(join(out, "index.html"), "utf8")
    const [row] = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    assert.equal(row.preview.label, "Actual browser capture")
    assert.equal(row.preview.dataUrl, "data:image/png;base64," + image.toString("base64"))
    assert.deepEqual(await readFile(join(out, "downloads", "ballot-screen.png")), image)

    const server = await serve(dir, 0)
    t.after(() => server.close())
    if (!server.listening) await once(server, "listening")
    const url = "http://127.0.0.1:" + server.address().port + "/downloads/ballot-screen.png"
    const response = await fetch(url)
    assert.equal(response.headers.get("content-type"), "image/png")
    assert.match(response.headers.get("content-disposition"), /^inline;/)
    assert.deepEqual(Buffer.from(await response.arrayBuffer()), image)

    await writeFile(join(dir, "run.json"), JSON.stringify({...pc08, caseId: "unrelated-case"}))
    assert.equal((await fetch(url)).status, 404)
    await writeFile(join(dir, "run.json"), JSON.stringify(pc08))
    await writeFile(join(dir, "ballot-screen.png"), ballotPng(ballotPngChunk("tEXt", Buffer.from("private"))))
    assert.equal((await fetch(url)).status, 503)
})

test("a demo ballot enforces its two-seat limit without sending or retaining a vote", async t => {
    const dir = await fixture(t)
    await addDownloads(dir)
    const [row] = await snapshot(dir)
    const script = await readFile(new URL("viewer.js", import.meta.url), "utf8")
    const elements = []
    const context = {
        document: {createElement(tag) {
            const element = {tag, append() {}, setAttribute() {}, focus() {}, checked: false}
            elements.push(element)
            return element
        }},
        setup: row.setup,
    }
    new Script(script.slice(script.indexOf("function make("), script.indexOf("function inspect(")) +
        "\nexploreSetup(setup)").runInNewContext(context)
    const [alice, bob, carol] = elements.filter(el => el.tag === "input")
    const output = elements.find(el => el.tag === "output")
    assert.match(output.textContent, /Choose at least 1/)
    alice.checked = true
    alice.onchange()
    assert.match(output.textContent, /Valid selection/)
    bob.checked = true
    bob.onchange()
    assert.equal(carol.disabled, true)
    assert.equal(alice.disabled, false)
    assert.match(output.textContent, /Limit reached/)
    elements.find(el => el.tag === "button").onclick()
    assert.equal(alice.checked || bob.checked || carol.disabled, false)
    const summary = execFileSync(process.execPath, [join(cli, "..", "summary.mjs"), dir], {encoding: "utf8"})
    assert.match(summary, /Select 1 to 2 from Alice, Bob, Carol/)
})

test("the Actions reader trusts only validated data and known files, never remote scripts", async t => {
    const {unpack, loadRun} = await import("./actions.mjs")
    await assert.rejects(loadRun("../other", snapshot), /numeric/)
    const dir = await fixture(t)
    await addDownloads(dir)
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
    await unpack(archive, work, false)
    assert.deepEqual(await snapshot(work), expected)
    await assert.rejects(readFile(join(work, "extra.txt")), {code: "ENOENT"})
    await assert.rejects(unpack(archive, work, true), /Unexpected scenario/)
    const trusted = join(dir, "local")
    await build(work, trusted)
    assert.doesNotMatch(await readFile(join(trusted, "index.html"), "utf8"), /injected/)
    assert.deepEqual(await readFile(join(trusted, "downloads", "tally-report.html")), productReport)
})

test("replay commands are limited to completed council milestones; partial replay never passes", async t => {
    const dir = await fixture(t)
    const path = join(dir, "run.json")
    const steps = ["imported", "ceremony", "open", "cast", "", "", "", "tally"].map(replay =>
        ({title: "Step", status: "passed", replay}))
    await writeFile(path, JSON.stringify({...base, status: "skipped", steps}))
    const [row] = await snapshot(dir)
    assert.equal(row.status, "skipped")
    assert.deepEqual(row.tally, tally)
    assert.equal(row.steps[7].replay, "tally")
    steps[7].status = "failed"
    steps[0].replay = "imported; unsafe"
    await writeFile(path, JSON.stringify({...base, status: "failed", steps}))
    const [failed] = await snapshot(dir)
    assert.equal(failed.steps[0].replay, undefined)
    assert.equal(failed.steps[1].replay, "ceremony")
    assert.equal(failed.steps[7].replay, undefined)
    assert.equal(failed.tally, undefined)
    await writeFile(path, JSON.stringify({...base, caseId: "unrelated", status: "failed", steps}))
    assert.equal((await snapshot(dir))[0].steps[1].replay, undefined)
})

test("inspect a verified import during a later failure without disclosing a download or raw fields", async t => {
    const dir = await fixture(t)
    const run = {...base, status: "failed", verifiedElectorate: 700, event: {name: "not published"},
        steps: [{title: "Import", status: "passed", replay: "imported"}, {title: "Key ceremony", status: "failed"}]}
    await writeFile(join(dir, "run.json"), JSON.stringify(run))
    const [row] = await snapshot(dir)
    assert.equal(row.event.eligible, 700)
    assert.equal(row.event.event, "Council election")
    assert.equal(row.event.max, 2)
    assert.equal(row.downloads, undefined)
    assert.equal(row.tally, undefined)
    await writeFile(join(dir, "run.json"), JSON.stringify({...run, verifiedElectorate: "unsafe"}))
    await assert.rejects(snapshot(dir))
    await writeFile(join(dir, "run.json"), JSON.stringify({...run, steps: [{title: "Import", status: "failed"}]}))
    assert.equal((await snapshot(dir))[0].event, undefined)
})

test("Robot and native PC-08 preserve distinct browser images in the same report", async t => {
    const root = await fixture(t)
    await rename(join(root, "run.json"), join(root, "ignore.json"))
    const versions = [
        ["robot", "pc08-voting-portal-ballot", "ballot-screen.png", ballotPng()],
        ["native", "pc08-native-browser", "pc08-native-ballot.png", ballotPng(ballotPngChunk("IDAT", Buffer.from([2])))],
    ]
    for (const [folder, caseId, path, bytes] of versions) {
        const dir = join(root, folder)
        await mkdir(dir)
        await writeFile(join(dir, "run.json"), JSON.stringify({
            ...base, caseId, artifacts: [{path, kind: "png"}],
        }))
        await writeFile(join(dir, path), bytes)
    }
    const out = join(root, "combined")
    await build(root, out)
    const html = await readFile(join(out, "index.html"), "utf8")
    const rows = JSON.parse(html.match(/id="data">([\s\S]*?)<\/script>/)[1])
    for (const [, id, path, bytes] of versions) {
        assert.equal(rows.find(row => row.caseId === id).preview.dataUrl, "data:image/png;base64," + bytes.toString("base64"))
        assert.deepEqual(await readFile(join(out, "downloads", path)), bytes)
    }
})
