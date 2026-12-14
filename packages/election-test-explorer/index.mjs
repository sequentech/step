// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// One read-only renderer for an extracted Actions artifact and a private Codespace.
import {createServer} from "node:http"
import {lstat, mkdir, readFile, readdir, realpath, writeFile} from "node:fs/promises"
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

async function readCase(dir) {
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
    return row
}

export async function snapshot(root) {
    const rows = []
    async function collect(dir, depth) {
        const files = await readdir(dir, {withFileTypes: true})
        if (files.some(file => file.name === "run.json")) {
            rows.push(await readCase(dir))
            return
        }
        for (const entry of files) {
            if (entry.isDirectory() && depth < 4) await collect(join(dir, entry.name), depth + 1)
        }
    }
    await collect(root, 0)
    requireValid(new Set(rows.map(row => row.caseId)).size === rows.length)
    return rows.sort((a, b) => a.caseId.localeCompare(b.caseId))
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
    const rows = await snapshot(root)
    requireValid(rows.length > 0)
    const report = await page(rows)
    // Never mix a failed run with a stale report from another job.
    await mkdir(out)
    await writeFile(join(out, "index.html"), report, {flag: "wx"})
}

export async function serve(root, port = 4178) {
    const html = await page(null)
    const server = createServer(async (req, res) => {
        res.setHeader("Cache-Control", "no-store")
        res.setHeader("X-Content-Type-Options", "nosniff")
        res.setHeader("Cross-Origin-Resource-Policy", "same-origin")
        const {host} = req.headers
        const local = ["localhost", "127.0.0.1"].some(ip => host === ip + ":" + server.address().port)
        const codespace = process.env.CODESPACE_NAME
        const domain = process.env.GITHUB_CODESPACES_PORT_FORWARDING_DOMAIN || "app.github.dev"
        if (!local && !(codespace && host === codespace + "-" + port + "." + domain)) {
            return res.writeHead(403).end()
        }
        if (req.method !== "GET") return res.writeHead(405).end()
        if (req.url === "/") return res.writeHead(200, {"Content-Type": "text/html; charset=utf-8"}).end(html)
        if (req.url !== "/runs.json") return res.writeHead(404).end()
        try {
            const rows = await snapshot(root)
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
