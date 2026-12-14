// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// One read-only renderer for an extracted Actions artifact and a private Codespace.
import {createServer} from "node:http"
import {constants} from "node:fs"
import {lstat, mkdir, open, readFile, readdir, realpath, writeFile} from "node:fs/promises"
import {join} from "node:path"
import {pathToFileURL} from "node:url"

function requireValid(ok) {
    if (!ok) throw new Error("Invalid or unsupported election test report")
}

function label(value) {
    requireValid(typeof value === "string" && value.trim() && value.length <= 2000)
    return value
}

function status(value) {
    requireValid(["passed", "failed", "running", "skipped", "pending"].includes(value))
    return value
}

function duration(value) {
    if (value == null) return undefined
    requireValid(Number.isFinite(value) && value >= 0)
    return value
}

async function readJson(dir, name) {
    const path = join(dir, name)
    const info = await lstat(path)
    requireValid(info.isFile() && info.nlink === 1 && info.size < 1024 * 1024)
    const data = await readFile(path, "utf8")
    try {
        return JSON.parse(data)
    } catch {
        throw new Error("Invalid election test JSON")
    }
}

// Only publish the synthetic council's numeric totals. Never serve the result
// directory, raw API responses, arbitrary files or paths supplied by a browser.
function tallySummary(data) {
    const names = ["Alice", "Bob", "Carol"]
    const counts = (obj, keys) => {
        requireValid(Object.keys(obj).length === keys.length)
        for (const key of keys) requireValid(Number.isSafeInteger(obj[key]) && obj[key] >= 0)
        return obj
    }
    const elected = data.elected_candidates
    requireValid(Array.isArray(elected) && elected.every(name => names.includes(name)))
    return {
        turnout: counts(data.turnout, ["eligible", "total_votes", "total_valid_votes",
                                      "total_blank_votes", "total_invalid_votes"]),
        candidate_totals: counts(data.candidate_totals, names),
        elected_candidates: elected,
    }
}

// These are fixed outputs from the isolated Rust plurality scenario, not
// arbitrary archive entries, product realm dumps, or input paths from a URL.
const DOWNLOADS = new Map([
    ["election-setup.json", {label: "Election setup", format: "JSON", type: "application/json"}],
    ["tally-report.html", {label: "Tally report", format: "HTML", type: "text/html; charset=utf-8"}],
])

const BALLOT_CASE = "pc08-voting-portal-ballot"
const BALLOT_CAPTURE = "ballot-screen.png"

// The browser ingester checks the exact Robot result, screenshot bounds and PNG CRCs.
// Also reject anything but a metadata-free PNG here, even in a local results directory.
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

function validateSetup(contents) {
    const doc = JSON.parse(contents)
    const names = doc.candidates.map(candidate => candidate.presentation.i18n.en.name)
    const tag = /^Council election ([a-f0-9]{12})$/.exec(doc.election_event.presentation.i18n.en.name)?.[1]
    requireValid(tag && doc.elections.length === 1 && doc.elections[0].external_id === "council-" + tag
        && doc.contests.length === 1 && doc.contests[0].counting_algorithm === "plurality-at-large"
        && doc.areas.length === 1 && doc.areas[0].name === "Council district"
        && names.sort().join(",") === "Alice,Bob,Carol")
    // A portable setup uses the destination's default realm. Never include even
    // a synthetic realm, account, report package or completed ceremony.
    requireValid(doc.keycloak_event_realm == null
        && ["keys_ceremonies", "reports", "applications", "scheduled_events"].every(
            key => doc[key] == null || Array.isArray(doc[key]) && doc[key].length === 0))
    const pending = [doc]
    while (pending.length) {
        for (const [key, value] of Object.entries(pending.pop())) {
            if (value == null) continue
            if (/^(?:password|credentials|api[-_]?key|private[-_]?key|secret|client[-_]?secret|access[-_]?token|refresh[-_]?token|users|voters)$/i.test(key)) {
                requireValid(typeof value === "string" && !value || Array.isArray(value) && !value.length)
            }
            if (typeof value === "object") pending.push(value)
        }
    }
}

async function readDownload(dir, name) {
    const handle = await open(join(dir, name), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
        const info = await handle.stat()
        const {size, nlink} = info
        // Bound memory even if a cooperating test producer replaces a file mid-read.
        requireValid(nlink === 1 && size > 0 && size <= 2 * 1024 * 1024 && info.isFile())
        const buffer = Buffer.alloc(size + 1)
        let offset = 0
        while (offset < buffer.length) {
            const {bytesRead} = await handle.read(buffer, offset, buffer.length - offset, offset)
            if (!bytesRead) break
            offset += bytesRead
        }
        requireValid(offset === size)
        const data = buffer.subarray(0, size)
        if (name === BALLOT_CAPTURE) {
            validateBallotCapture(data)
            return data
        }
        const contents = new TextDecoder("utf-8", {fatal: true}).decode(data)
        if (name === "election-setup.json") validateSetup(contents)
        else requireValid(/^\s*(?:<!doctype html[^>]*>\s*)?<html[\s>]/i.test(contents)
            && contents.includes("<title>Electoral Results</title>")
            && ["Alice", "Bob", "Carol"].every(candidate => contents.includes(candidate)))
        return data
    } finally {
        await handle.close()
    }
}

async function readCase(dir, files) {
    const run = await readJson(dir, "run.json")
    requireValid(run.schemaVersion === 1 && Array.isArray(run.steps) && Array.isArray(run.artifacts))
    const steps = run.steps.map(step => ({
        title: label(step.title),
        status: status(step.status),
        detail: step.detail ? label(step.detail) : undefined,
        expected: step.expected ? label(step.expected) : undefined,
        actual: step.actual ? label(step.actual) : undefined,
        durationMs: duration(step.durationMs),
    }))
    requireValid(run.status !== "passed" || (steps.length && steps.every(step => step.status === "passed")))
    const row = {
        caseId: label(run.caseId),
        title: label(run.title),
        status: status(run.status),
        sha: /^[0-9a-f]{40}$/i.test(run.buildSha) ? run.buildSha : undefined,
        durationMs: duration(run.durationMs),
        steps,
    }
    if (run.artifacts.some(file => file.path === "tally-summary.json")) {
        row.tally = tallySummary(await readJson(dir, "tally-summary.json"))
    }
    if (row.caseId === "plurality-five-ballot" && row.status === "passed") {
        for (const [name, {label, format}] of DOWNLOADS) {
            if (!run.artifacts.some(artifact => artifact.path === name)) continue
            files.set(name, await readDownload(dir, name))
            row.downloads ??= []
            row.downloads.push({label, format, name})
        }
    }
    if (row.caseId === BALLOT_CASE && row.status === "passed"
        && run.artifacts.some(file => file.path === BALLOT_CAPTURE && file.kind === "png")) {
        files.set(BALLOT_CAPTURE, await readDownload(dir, BALLOT_CAPTURE))
        row.preview = {label: "Actual browser capture", path: "./downloads/" + BALLOT_CAPTURE}
    }
    return row
}

async function collectReport(root) {
    const rows = []
    const attachments = new Map()
    async function collect(dir, depth) {
        const files = await readdir(dir, {withFileTypes: true})
        if (files.some(file => file.name === "run.json")) {
            rows.push(await readCase(dir, attachments))
            return
        }
        for (const entry of files) {
            if (entry.isDirectory() && depth < 4) await collect(join(dir, entry.name), depth + 1)
        }
    }
    await collect(root, 0)
    requireValid(new Set(rows.map(row => row.caseId)).size === rows.length)
    return {rows: rows.sort((a, b) => a.caseId.localeCompare(b.caseId)), attachments}
}

export async function snapshot(root) {
    return (await collectReport(root)).rows
}

async function page(rows) {
    const [html, script, css] = await Promise.all(["index.html", "viewer.js", "viewer.css"].map(
        path => readFile(new URL(path, import.meta.url), "utf8")
    ))
    // Avoid closing a script element even when a test name contains HTML.
    const data = JSON.stringify(rows).replaceAll("<", "\\u003c")
    return html.replace("/* styles */", () => css)
        .replace("/* script */", () => script).replace("/* results */", () => data)
}

export async function build(root, out) {
    const {rows, attachments} = await collectReport(root)
    requireValid(rows.length > 0)
    // A relative file:// image is blocked by some browsers' CSP interpretation.
    // Keep the offline preview self-contained and retain the original PNG alongside it.
    for (const row of rows) {
        if (row.preview) row.preview.dataUrl = "data:image/png;base64," + attachments.get(BALLOT_CAPTURE).toString("base64")
    }
    const report = await page(rows)
    // Never mix a failed run with a stale report from another job.
    await mkdir(out)
    if (attachments.size) {
        const downloads = join(out, "downloads")
        await mkdir(downloads)
        for (const [name, data] of attachments) {
            await writeFile(join(downloads, name), data, {flag: "wx"})
        }
    }
    await writeFile(join(out, "index.html"), report, {flag: "wx"})
}

export async function serve(root, port = 4178) {
    const html = await page(null)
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
        const requested = req.url?.startsWith("/downloads/") ? req.url.slice("/downloads/".length) : ""
        const ballot = requested === BALLOT_CAPTURE
        if (req.url !== "/runs.json" && !ballot && !DOWNLOADS.has(requested)) return res.writeHead(404).end()
        try {
            const {rows, attachments} = await collectReport(root)
            if (requested) {
                if (!attachments.has(requested)) return res.writeHead(404).end()
                return res.writeHead(200, {
                    "Content-Type": ballot ? "image/png" : DOWNLOADS.get(requested).type,
                    "Content-Disposition": `${ballot ? "inline" : "attachment"}; filename="${requested}"`,
                    "Content-Security-Policy": "sandbox; default-src 'none'",
                }).end(attachments.get(requested))
            }
            res.writeHead(200, {"Content-Type": "application/json"}).end(JSON.stringify(rows))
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
    } else if (cmd === "serve" && input) {
        const server = await serve(await realpath(input))
        server.once("listening", () => console.log("Election Test Explorer: http://127.0.0.1:4178"))
    } else {
        throw new Error("Usage: node index.mjs serve RUN_DIR | export RUN_DIR NEW_REPORT_DIR")
    }
}
