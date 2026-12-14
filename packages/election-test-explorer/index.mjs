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
const NATIVE_BALLOT_CASE = "pc08-native-browser"
const NATIVE_BALLOT_CAPTURE = "pc08-native-ballot.png"
const ballotImages = new Set([BALLOT_CAPTURE, NATIVE_BALLOT_CAPTURE])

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

// Verify *bytes*, not just parsed keys: duplicate JSON properties, extra metadata
// and alternate encodings cannot sneak into a portable download. The driver
// imports this exact synthetic template and verifies its persisted relationships.
const template = await readFile(new URL("council-setup.json", import.meta.url), "utf8")

function verifySetup(bytes) {
    const tag = /"name": "Council election ([a-f0-9]{12})"/.exec(bytes.toString("utf8"))?.[1]
    requireValid(tag && bytes.equals(Buffer.from(template.replaceAll("{{tag}}", tag))))
}

function eventOverview(bytes) {
    const doc = JSON.parse(bytes)
    const title = row => row.presentation.i18n.en.name
    const [election] = doc.elections
    const [contest] = doc.contests
    return {
        event: title(doc.election_event), election: title(election), district: doc.areas[0].name,
        channels: Object.keys(election.voting_channels).filter(key => election.voting_channels[key]),
        revotes: election.num_allowed_revotes, contest: title(contest), seats: contest.winning_candidates_num,
        method: contest.counting_algorithm, min: contest.min_votes, max: contest.max_votes,
        candidates: doc.candidates.map(title),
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
        if (ballotImages.has(name)) {
            validateBallotCapture(data)
            return data
        }
        const contents = new TextDecoder("utf-8", {fatal: true}).decode(data)
        if (name === "election-setup.json") verifySetup(data)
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
    const milestones = ["imported", "ceremony", "open", "cast", null, null, null, "tally"]
    const firstUnfinished = run.steps.findIndex(step => step.status !== "passed")
    const steps = run.steps.map((step, index) => ({
        // Only offer fixed local commands for reached native story checkpoints.
        ...(run.caseId === "plurality-five-ballot" && (firstUnfinished < 0 || index < firstUnfinished) &&
            milestones[index] && step.replay === milestones[index] ? {replay: step.replay} : {}),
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
    if (steps[0]?.replay === "imported" && run.verifiedElectorate !== undefined) {
        const count = run.verifiedElectorate
        requireValid(Number.isSafeInteger(count) && count >= 5 && count <= 1000)
        // The driver checks the imported district, rules, candidates and census
        // before the milestone. Never include the raw tenant or census fields.
        row.verifiedElectorate = count
        row.event = {...eventOverview(template), event: "Council election", eligible: count}
    }
    const replay = row.status === "skipped" && steps[7]?.replay === "tally"
    if ((replay || row.status === "passed") && run.artifacts.some(file => file.path === "tally-summary.json")) {
        row.tally = tallySummary(await readJson(dir, "tally-summary.json"))
    }
    if (row.caseId === "plurality-five-ballot" && row.status === "passed") {
        for (const [name, {label, format}] of DOWNLOADS) {
            if (!run.artifacts.some(artifact => artifact.path === name)) continue
            const bytes = await readDownload(dir, name)
            files.set(name, bytes)
            if (name === "election-setup.json") row.setup = eventOverview(bytes)
            row.downloads ??= []
            row.downloads.push({label, format, name})
        }
    }
    const capture = row.caseId === BALLOT_CASE ? BALLOT_CAPTURE :
        row.caseId === NATIVE_BALLOT_CASE ? NATIVE_BALLOT_CAPTURE : null
    if (capture && row.status === "passed"
        && run.artifacts.some(file => file.path === capture && file.kind === "png")) {
        files.set(capture, await readDownload(dir, capture))
        row.preview = {label: "Actual browser capture", path: "./downloads/" + capture}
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
        if (row.preview) row.preview.dataUrl = "data:image/png;base64," + attachments.get(row.preview.path.slice("./downloads/".length)).toString("base64")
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
    return serveReport(() => collectReport(root), port)
}

export async function serveActions(id, port = 4178) {
    const {loadRun} = await import("./actions.mjs")
    const report = await loadRun(id, collectReport)
    return serveReport(() => report, port, report.rows)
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
        const requested = req.url?.startsWith("/downloads/") ? req.url.slice("/downloads/".length) : ""
        const ballot = ballotImages.has(requested)
        if (req.url !== "/runs.json" && !ballot && !DOWNLOADS.has(requested)) return res.writeHead(404).end()
        try {
            const {rows, attachments} = await readReport()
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
    } else if (["serve", "actions"].includes(cmd) && input) {
        const server = cmd === "actions" ? await serveActions(input) : await serve(await realpath(input))
        server.once("listening", () => console.log("Election Test Explorer: " + viewerUrl(server.address().port)))
    } else {
        throw new Error("Usage: node index.mjs serve RUN_DIR | actions RUN_ID | export RUN_DIR NEW_REPORT_DIR")
    }
}
