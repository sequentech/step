// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// One read-only renderer for an extracted Actions artifact and a private Codespace.
//
// The data is step-robot's Explorer format (schema version 2): every lane of the
// battery, whether step-robot or Robot Framework ran it, is converted from its
// output.xml by `step-robot --explorer`. A running lane writes explorer.jsonl,
// one line per finished test; a finished lane writes explorer.json. The PC-08
// Voting Portal capture (step-record-pc08) keeps its own run.json.
import {createServer} from "node:http"
import {constants} from "node:fs"
import {lstat, mkdir, open, readFile, readdir, realpath, writeFile} from "node:fs/promises"
import {join, relative} from "node:path"
import {pathToFileURL} from "node:url"

const STATUSES = ["passed", "failed", "skipped", "not-run"]
const MAX_RUN_BYTES = 128 * 1024 * 1024
const MAX_TESTS = 20000
const MAX_DEPTH = 12

export const BALLOT_CASE = "pc08-voting-portal-ballot"
export const BALLOT_CAPTURE = "ballot-screen.png"

function requireValid(ok) {
    if (!ok) throw new Error("Invalid or unsupported election test report")
}

function label(value, max = 8000) {
    requireValid(typeof value === "string" && value.trim() && value.length <= max)
    return value
}

function optionalText(value, max = 8000) {
    if (value == null || value === "") return undefined
    requireValid(typeof value === "string" && value.length <= max)
    return value
}

function status(value) {
    requireValid(STATUSES.includes(value))
    return value
}

function duration(value) {
    if (value == null) return undefined
    requireValid(Number.isFinite(value) && value >= 0)
    return value
}

async function readBytes(path, max) {
    const handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
        const info = await handle.stat()
        // Bound memory even if a cooperating test producer replaces a file mid-read.
        requireValid(info.isFile() && info.nlink === 1 && info.size <= max)
        const buffer = Buffer.alloc(info.size + 1)
        let offset = 0
        while (offset < buffer.length) {
            const {bytesRead} = await handle.read(buffer, offset, buffer.length - offset, offset)
            if (!bytesRead) break
            offset += bytesRead
        }
        requireValid(offset === info.size)
        return buffer.subarray(0, info.size)
    } finally {
        await handle.close()
    }
}

function parseJson(text) {
    try {
        return JSON.parse(text)
    } catch {
        throw new Error("Invalid election test JSON")
    }
}

// Copy only known fields, so unknown data never reaches the page.
function step(data, depth) {
    requireValid(data && typeof data === "object" && depth <= MAX_DEPTH)
    const out = {title: label(data.title === "" ? "(empty)" : data.title), status: status(data.status)}
    const kind = optionalText(data.kind, 40)
    if (kind) out.kind = kind
    if (data.args !== undefined) {
        requireValid(Array.isArray(data.args) && data.args.length <= 200)
        out.args = data.args.map(arg => {
            requireValid(typeof arg === "string" && arg.length <= 8000)
            return arg
        })
    }
    const message = optionalText(data.message)
    if (message) out.message = message
    const ms = duration(data.durationMs)
    if (ms !== undefined) out.durationMs = ms
    if (data.steps !== undefined) {
        requireValid(Array.isArray(data.steps))
        out.steps = data.steps.map(child => step(child, depth + 1))
    }
    if (data.truncated === true) out.truncated = true
    return out
}

function testCase(data, run) {
    requireValid(data && typeof data === "object")
    const out = {
        id: label(data.id),
        run,
        suite: label(data.suite),
        name: label(data.name),
        status: status(data.status),
        tags: [],
        steps: [],
    }
    const source = optionalText(data.source, 400)
    if (source) {
        requireValid(/^[\w./ -]+$/.test(source) && !source.split("/").includes(".."))
        out.source = source
    }
    if (data.line !== undefined) {
        requireValid(Number.isSafeInteger(data.line) && data.line > 0)
        out.line = data.line
    }
    const doc = optionalText(data.doc)
    if (doc) out.doc = doc
    requireValid(Array.isArray(data.tags) && data.tags.length <= 200)
    out.tags = data.tags.map(tag => label(tag, 400))
    const message = optionalText(data.message)
    if (message) out.message = message
    const ms = duration(data.durationMs)
    if (ms !== undefined) out.durationMs = ms
    if (data.start !== undefined) {
        requireValid(typeof data.start === "string" && /^\d{4}-\d\d-\d\dT[\d:.]+$/.test(data.start))
        out.start = data.start
    }
    requireValid(Array.isArray(data.steps))
    out.steps = data.steps.map(child => step(child, 0))
    if (data.truncated === true) out.truncated = true
    return out
}

function runInfo(data, complete) {
    requireValid(data && typeof data === "object" && data.schemaVersion === 2)
    const metadata = {}
    if (data.metadata !== undefined) {
        requireValid(data.metadata && typeof data.metadata === "object" && !Array.isArray(data.metadata))
        for (const [key, value] of Object.entries(data.metadata)) {
            metadata[label(key, 200)] = optionalText(value, 2000) ?? ""
        }
    }
    const run = {
        name: label(data.name, 400),
        complete,
        generator: optionalText(data.generator, 200),
        generated: optionalText(data.generated, 40),
        metadata,
    }
    if (complete) {
        run.status = status(data.status)
        run.durationMs = duration(data.durationMs)
        requireValid(data.errors === undefined || Array.isArray(data.errors))
        run.errors = (data.errors || []).slice(0, 200).map(error => label(error))
    }
    return run
}

async function readRun(dir, name) {
    const text = new TextDecoder("utf-8", {fatal: true}).decode(await readBytes(join(dir, name), MAX_RUN_BYTES))
    if (name === "explorer.json") {
        const data = parseJson(text)
        const run = runInfo(data, true)
        requireValid(Array.isArray(data.tests) && data.tests.length <= MAX_TESTS)
        return {run, tests: data.tests}
    }
    // A live lane: a header line, then one line per finished test. A line still
    // being written is not yet a result.
    const lines = text.split("\n")
    const last = lines.pop()
    const records = lines.filter(line => line.trim()).map(parseJson)
    if (last.trim()) {
        try {
            records.push(JSON.parse(last))
        } catch {
            // Incomplete last line.
        }
    }
    requireValid(records.length && records[0].kind === "run" && records.length <= MAX_TESTS + 1)
    const run = runInfo(records[0], false)
    run.status = "running"
    return {run, tests: records.slice(1).map(record => {
        requireValid(record.kind === "test")
        return record
    })}
}

// The PC-08 capture keeps its version 1 run.json and a metadata-free PNG.
function validateBallotCapture(data) {
    const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    requireValid(data.subarray(0, 8).equals(signature))
    let offset = 8
    let hasData = false
    while (offset + 12 <= data.length) {
        const size = data.readUInt32BE(offset)
        const kind = data.toString("ascii", offset + 4, offset + 8)
        const end = offset + size + 12
        requireValid(end <= data.length)
        if (offset === 8 && kind === "IHDR" && size === 13) {
            const width = data.readUInt32BE(offset + 8)
            const height = data.readUInt32BE(offset + 12)
            requireValid(width >= 120 && width <= 1280 && height >= 180 && height < 900)
        } else if (offset !== 8 && kind === "IDAT" && size > 0) {
            hasData = true
        } else {
            requireValid(kind === "IEND" && size === 0 && hasData && end === data.length)
            return
        }
        offset = end
    }
    requireValid(false)
}

const legacyStatus = {passed: "passed", failed: "failed", skipped: "skipped", running: "not-run", pending: "not-run"}

async function readCapture(dir, attachments) {
    const data = parseJson((await readBytes(join(dir, "run.json"), 1024 * 1024)).toString("utf8"))
    requireValid(data.schemaVersion === 1 && data.caseId === BALLOT_CASE && Array.isArray(data.steps)
        && Array.isArray(data.artifacts) && Object.hasOwn(legacyStatus, data.status))
    const run = {name: "Voting Portal capture", complete: data.status !== "running", metadata: {}}
    run.status = run.complete ? legacyStatus[data.status] : "running"
    const test = {
        id: BALLOT_CASE,
        suite: run.name,
        name: label(data.title),
        status: legacyStatus[data.status],
        tags: ["lane-browser", "PC-08"],
        durationMs: duration(data.durationMs),
        steps: data.steps.map(item => {
            requireValid(Object.hasOwn(legacyStatus, item.status))
            const message = [item.detail, item.expected && "Expected: " + item.expected,
                item.actual && "Observed: " + item.actual].filter(Boolean).join("\n")
            return {title: label(item.title), status: legacyStatus[item.status], message: message || undefined,
                durationMs: duration(item.durationMs)}
        }),
    }
    requireValid(test.status !== "passed" || test.steps.every(item => item.status === "passed"))
    if (test.status === "passed" && data.artifacts.some(file => file.path === BALLOT_CAPTURE && file.kind === "png")) {
        const bytes = await readBytes(join(dir, BALLOT_CAPTURE), 2 * 1024 * 1024)
        validateBallotCapture(bytes)
        attachments.set(BALLOT_CAPTURE, bytes)
        test.preview = {label: "Actual browser capture", path: "./downloads/" + BALLOT_CAPTURE}
    }
    return {run, tests: [test]}
}

function counts(tests) {
    const out = Object.fromEntries(STATUSES.map(key => [key, 0]))
    for (const test of tests) out[test.status]++
    return out
}

async function collectReport(root) {
    const runs = []
    const tests = []
    const attachments = new Map()
    async function collect(dir, depth) {
        const entries = await readdir(dir, {withFileTypes: true})
        // A linked result file is refused when read, never skipped: a lane must not vanish.
        const names = new Set(entries.filter(entry => entry.isFile() || entry.isSymbolicLink()).map(entry => entry.name))
        let found
        if (names.has("explorer.json")) found = await readRun(dir, "explorer.json")
        else if (names.has("explorer.jsonl")) found = await readRun(dir, "explorer.jsonl")
        else if (names.has("run.json")) found = await readCapture(dir, attachments)
        if (found) {
            // CI shards run lanes of the same name: label each run by its shard. A branch may
            // name its shard artifacts robot-election-<branch>-shard-<shard>.
            const shard = /(?:^|[\\/])robot-election-(?:[a-z0-9.-]+?-)?shard-([a-z0-9._-]+)(?:[\\/]|$)/i.exec(relative(root, dir))?.[1]
            found.run.label = shard ? shard + " · " + found.run.name : found.run.name
            const index = runs.length
            const caseTests = found.run.name === "Voting Portal capture" ? found.tests :
                found.tests.map(data => testCase(data, index))
            for (const test of caseTests) test.run = index
            found.run.counts = counts(caseTests)
            runs.push(found.run)
            tests.push(...caseTests)
            requireValid(tests.length <= MAX_TESTS)
            return
        }
        for (const entry of entries.sort((a, b) => a.name.localeCompare(b.name))) {
            if (entry.isDirectory() && depth < 4) await collect(join(dir, entry.name), depth + 1)
        }
    }
    await collect(root, 0)
    // The same story twice would make one result hide another.
    requireValid(new Set(tests.map(test => test.id)).size === tests.length)
    return {report: {runs, tests}, attachments}
}

export async function snapshot(root) {
    return (await collectReport(root)).report
}

async function page(report) {
    const [html, script, css] = await Promise.all(["index.html", "viewer.js", "viewer.css"].map(
        path => readFile(new URL(path, import.meta.url), "utf8")
    ))
    // Avoid closing a script element even when a test name contains HTML.
    const data = JSON.stringify(report).replaceAll("<", "\\u003c")
    return html.replace("/* styles */", () => css)
        .replace("/* script */", () => script).replace("/* results */", () => data)
}

export async function build(root, out) {
    const {report, attachments} = await collectReport(root)
    requireValid(report.tests.length > 0)
    // A relative file:// image is blocked by some browsers' CSP interpretation.
    // Keep the offline preview self-contained and retain the original PNG alongside it.
    for (const test of report.tests) {
        if (test.preview) test.preview.dataUrl = "data:image/png;base64," + attachments.get(BALLOT_CAPTURE).toString("base64")
    }
    const html = await page(report)
    // Never mix a failed run with a stale report from another job.
    await mkdir(out)
    if (attachments.size) {
        const downloads = join(out, "downloads")
        await mkdir(downloads)
        for (const [name, data] of attachments) {
            await writeFile(join(downloads, name), data, {flag: "wx"})
        }
    }
    await writeFile(join(out, "index.html"), html, {flag: "wx"})
}

export async function serve(root, port = 4178) {
    return serveReport(() => collectReport(root), port)
}

export async function serveActions(id, port = 4178) {
    const {loadRun} = await import("./actions.mjs")
    const loaded = await loadRun(id, collectReport)
    return serveReport(() => loaded, port, loaded.report)
}

export function viewerUrl(port) {
    const name = process.env.CODESPACE_NAME || ""
    const domain = process.env.GITHUB_CODESPACES_PORT_FORWARDING_DOMAIN || "app.github.dev"
    if (/^[a-z0-9][a-z0-9-]*$/i.test(name) && /^[a-z0-9.-]+$/i.test(domain)) {
        return "https://" + name + "-" + port + "." + domain
    }
    return "http://127.0.0.1:" + port
}

async function serveReport(readReport, port, saved = null) {
    const html = await page(saved)
    const server = createServer(async (req, res) => {
        res.setHeader("Cache-Control", "no-store")
        res.setHeader("X-Content-Type-Options", "nosniff")
        res.setHeader("Cross-Origin-Resource-Policy", "same-origin")
        const {host} = req.headers
        const boundPort = server.address().port
        const local = ["localhost", "127.0.0.1"].some(ip => host === ip + ":" + boundPort)
        const codespace = process.env.CODESPACE_NAME
        const domain = process.env.GITHUB_CODESPACES_PORT_FORWARDING_DOMAIN || "app.github.dev"
        if (!local && !(codespace && host === codespace + "-" + boundPort + "." + domain)) {
            return res.writeHead(403).end()
        }
        if (req.method !== "GET") return res.writeHead(405).end()
        if (req.url === "/") return res.writeHead(200, {"Content-Type": "text/html; charset=utf-8"}).end(html)
        const ballot = req.url === "/downloads/" + BALLOT_CAPTURE
        if (req.url !== "/runs.json" && !ballot) return res.writeHead(404).end()
        try {
            const {report, attachments} = await readReport()
            if (ballot) {
                if (!attachments.has(BALLOT_CAPTURE)) return res.writeHead(404).end()
                return res.writeHead(200, {
                    "Content-Type": "image/png",
                    "Content-Disposition": `inline; filename="${BALLOT_CAPTURE}"`,
                    "Content-Security-Policy": "sandbox; default-src 'none'",
                }).end(attachments.get(BALLOT_CAPTURE))
            }
            res.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(report))
        } catch {
            res.writeHead(503).end()
        }
    })
    return server.listen(port, "127.0.0.1")
}

if (process.argv[1] && import.meta.url === pathToFileURL(await realpath(process.argv[1])).href) {
    const [cmd, input, out] = process.argv.slice(2)
    if (cmd === "export" && input && out) {
        await build(await realpath(input), out)
    } else if (["serve", "actions"].includes(cmd) && input) {
        const server = cmd === "actions" ? await serveActions(input) : await serve(await realpath(input))
        server.once("listening", () => console.log("Election Test Explorer: " + viewerUrl(server.address().port)))
    } else {
        throw new Error("Usage: node index.mjs serve RUN_DIR | actions RUN_ID | export RUN_DIR NEW_REPORT_DIR")
    }
}
