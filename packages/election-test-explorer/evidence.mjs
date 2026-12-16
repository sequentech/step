// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// A test's evidence: the files the battery captured for it (exports, logs, reports) and
// the data of its portal views, written to `<lane dir>/evidence/<test id>/evidence.json`
// (contract v1, section 4). Evidence never decides whether a report loads: a manifest or
// file that fails a check is left out and named in the test's evidence problems.
import {constants} from "node:fs"
import {lstat, open, readdir} from "node:fs/promises"
import {basename, dirname, join} from "node:path"
import {VIEW_KINDS, viewMessage} from "./views.mjs"

export const FILE_KINDS = ["event-export", "tally-export", "report", "electoral-log", "event-log", "service-log", "other"]
export const MAX_FILE_BYTES = 25 * 1024 * 1024
export const MAX_TEST_BYTES = 60 * 1024 * 1024
// A view's data is inlined into a saved report, which must stay small enough to open.
export const MAX_INLINE_VIEW_BYTES = 8 * 1024 * 1024
const MAX_MANIFEST_BYTES = 256 * 1024
const MAX_ENTRIES = 20000
const FILE_NAME = /^[A-Za-z0-9._-]{1,120}$/
// Robot's test id: s1-s2-t3.
export const TEST_ID = /^s\d{1,6}(?:-s\d{1,6}){0,30}-t\d{1,6}$/
const MEDIA_TYPE = /^[a-z0-9][a-z0-9.+-]{0,60}\/[a-z0-9][a-z0-9.+-]{0,80}$/i
const VIEW_FIELDS = ["kind", "label", "file"]

class EvidenceError extends Error {}

function check(ok, problem) {
    if (!ok) throw new EvidenceError(problem)
}

/** A bare evidence file name: no path, no dot names, not the manifest. */
export function safeName(name) {
    return typeof name === "string" && FILE_NAME.test(name) && !/^\.+$/.test(name) &&
        name !== "evidence.json" && name !== "evidence.json.tmp"
}

/**
 * Robot's ids for a lane's tests, in the order the lane lists them: the root suite is s1,
 * its n-th child suite s1-sn, the m-th test of a suite <suite>-tm. explorer.json keeps
 * Robot's order and long suite names, so the ids match output.xml's.
 */
export function robotIds(tests) {
    const suites = new Map()
    const children = new Map()
    const tests_ = new Map()
    const suiteId = parts => {
        const key = parts.join("\u0000")
        if (suites.has(key)) return suites.get(key)
        let id = "s1"
        if (parts.length > 1) {
            const parent = suiteId(parts.slice(0, -1))
            const index = (children.get(parent) || 0) + 1
            children.set(parent, index)
            id = parent + "-s" + index
        }
        suites.set(key, id)
        return id
    }
    return tests.map(test => {
        const suite = suiteId(test.suite.split("."))
        const index = (tests_.get(suite) || 0) + 1
        tests_.set(suite, index)
        return suite + "-t" + index
    })
}

/** Where a lane keeps its evidence: beside its explorer/ directory, or inside the lane dir. */
export function evidenceRoot(laneDir) {
    return basename(laneDir) === "explorer" ? join(dirname(laneDir), "evidence") : join(laneDir, "evidence")
}

/** The bytes of a regular, unlinked file of at most `max` bytes. */
export async function readFileSafely(path, max) {
    const handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
        const info = await handle.stat()
        check(info.isFile() && info.nlink === 1, "not a regular file")
        check(info.size <= max, "larger than " + max + " bytes")
        const buffer = Buffer.alloc(info.size + 1)
        let offset = 0
        while (offset < buffer.length) {
            const {bytesRead} = await handle.read(buffer, offset, buffer.length - offset, offset)
            if (!bytesRead) break
            offset += bytesRead
        }
        check(offset === info.size, "changed while it was read")
        return buffer.subarray(0, info.size)
    } finally {
        await handle.close()
    }
}

function text(value, max, what) {
    check(typeof value === "string" && value.trim() && value.length <= max, what)
    return value
}

/** The manifest's known fields, checked; anything unknown is dropped. */
export function readManifest(data, id) {
    check(data && typeof data === "object" && !Array.isArray(data), "the manifest is not an object")
    check(data.version === 1, "unsupported manifest version " + JSON.stringify(data.version))
    check(data.test === id, "the manifest is for test " + JSON.stringify(String(data.test).slice(0, 60)) + ", not " + id)
    const manifest = {
        test: id,
        name: text(data.name, 8000, "the manifest has no test name"),
        reason: data.reason,
        files: [],
        views: [],
        problems: [],
    }
    check(["failed", "story-sample"].includes(data.reason), "unknown reason " + JSON.stringify(data.reason))
    const names = new Set()
    const unique = file => {
        check(safeName(file), "the file name " + JSON.stringify(String(file).slice(0, 130)) + " is not a bare file name")
        check(!names.has(file), "the file " + file + " is listed twice")
        names.add(file)
        return file
    }
    check(data.files === undefined || (Array.isArray(data.files) && data.files.length <= 100), "files is not a list of at most 100")
    for (const item of data.files || []) {
        check(item && typeof item === "object", "a file entry is not an object")
        const file = unique(item.file)
        check(FILE_KINDS.includes(item.kind), "the file " + file + " has an unknown kind")
        const entry = {file, kind: item.kind, label: text(item.label, 200, "the file " + file + " has no label")}
        if (item.mediaType !== undefined) {
            check(typeof item.mediaType === "string" && MEDIA_TYPE.test(item.mediaType), "the file " + file + " has an invalid media type")
            entry.mediaType = item.mediaType.toLowerCase()
        }
        manifest.files.push(entry)
    }
    check(data.views === undefined || (Array.isArray(data.views) && data.views.length <= 10), "views is not a list of at most 10")
    for (const item of data.views || []) {
        check(item && typeof item === "object", "a view entry is not an object")
        const file = unique(item.file)
        check(VIEW_KINDS.includes(item.kind), "the view " + file + " has an unknown kind")
        manifest.views.push(Object.fromEntries(VIEW_FIELDS.map(key => [key, key === "label" ?
            text(item.label, 200, "the view " + file + " has no label") : item[key]])))
    }
    check(data.problems === undefined || Array.isArray(data.problems), "problems is not a list")
    for (const problem of (data.problems || []).slice(0, 50)) {
        if (typeof problem === "string" && problem.trim()) manifest.problems.push(problem.slice(0, 2000))
    }
    return manifest
}

/** Whether a view's data has the shape its embed takes: the problem, or "" when it does. */
export function viewProblem(kind, data) {
    if (kind === "voter-ballot") {
        return viewMessage(kind, data) ? "" : "it is not a ballot preview document with an area"
    }
    if (!data || typeof data !== "object" || Array.isArray(data) || data.version !== 1) return "it is not version 1 view data"
    if (kind === "admin-event" && !(data.electionEvent && typeof data.electionEvent === "object")) return "it has no electionEvent"
    if (kind === "admin-tally" && !(data.results && typeof data.results === "object")) return "it has no results"
    return ""
}

// Parsed views, by path, size and time, so a live report does not parse them every poll.
const parsed = new Map()

async function readView(path, info) {
    const key = path + "\u0000" + info.size + "\u0000" + info.mtimeMs
    if (parsed.has(key)) return parsed.get(key)
    const bytes = await readFileSafely(path, MAX_FILE_BYTES)
    let data
    try {
        data = JSON.parse(new TextDecoder("utf-8", {fatal: true}).decode(bytes))
    } catch {
        throw new EvidenceError("not valid JSON")
    }
    if (parsed.size > 200) parsed.clear()
    parsed.set(key, data)
    return data
}

async function plainFile(path) {
    try {
        const info = await lstat(path)
        return info.isFile() && !info.isSymbolicLink() && info.nlink === 1 ? info : "link"
    } catch (error) {
        if (error.code === "ENOENT") return null
        throw error
    }
}

/**
 * Adds `files`, `views` and `evidence` to the lane's tests that have evidence, and returns
 * what the report serves or copies: a map from each href to `{path, bytes, mediaType, data?}`.
 */
export async function attachEvidence(laneDir, tests, run) {
    const downloads = new Map()
    const root = evidenceRoot(laneDir)
    // A missing, linked or unreadable evidence root leaves the lane as it is.
    let entries
    try {
        const info = await lstat(root)
        if (!info.isDirectory() || info.isSymbolicLink()) return downloads
        entries = (await readdir(root, {withFileTypes: true})).slice(0, MAX_ENTRIES)
    } catch {
        return downloads
    }
    // step-robot records Robot's id; older reports only have the lane's order to go by.
    const ids = robotIds(tests)
    const byId = new Map(ids.map((id, index) => [tests[index].robotId || id, tests[index]]))
    for (const entry of entries.sort((a, b) => a.name.localeCompare(b.name))) {
        if (!TEST_ID.test(entry.name)) continue
        const id = entry.name
        const dir = join(root, id)
        let test = byId.get(id)
        const problems = []
        try {
            check(entry.isDirectory() && !entry.isSymbolicLink(), "the evidence folder is a link or a file")
            let bytes
            try {
                bytes = await readFileSafely(join(dir, "evidence.json"), MAX_MANIFEST_BYTES)
            } catch (error) {
                // Not written yet: the manifest is written last.
                if (error.code === "ENOENT") continue
                throw new EvidenceError("evidence.json is " + (error instanceof EvidenceError ? error.message : "unreadable"))
            }
            let data
            try {
                data = JSON.parse(new TextDecoder("utf-8", {fatal: true}).decode(bytes))
            } catch {
                throw new EvidenceError("evidence.json is not valid JSON")
            }
            const manifest = readManifest(data, id)
            if (!test || test.name !== manifest.name) {
                // Ids follow the order of the lane's tests: if they ever disagree, a unique name decides.
                const named = tests.filter(item => item.name === manifest.name)
                if (named.length !== 1) continue
                test = named[0]
            }
            if (test.evidence) continue
            problems.push(...manifest.problems)
            let total = 0
            const accept = async (file, max) => {
                const path = join(dir, file)
                const info = await plainFile(path)
                if (!info) return problems.push(file + " is listed but missing"), null
                if (info === "link") return problems.push(file + " is a link or not a regular file; left out"), null
                if (info.size > max) return problems.push(file + " is larger than " + Math.round(max / 1048576) + " MB; left out"), null
                if (total + info.size > MAX_TEST_BYTES) return problems.push(file + " would take the test's evidence over 60 MB; left out"), null
                total += info.size
                return {path, info}
            }
            const href = file => "downloads/" + run + "/" + id + "/" + file
            const files = []
            for (const item of manifest.files) {
                const found = await accept(item.file, MAX_FILE_BYTES)
                if (!found) continue
                const out = {label: item.label, kind: item.kind, href: href(item.file), bytes: found.info.size}
                if (item.mediaType) out.mediaType = item.mediaType
                files.push(out)
                downloads.set(out.href, {path: found.path, bytes: found.info.size, mediaType: item.mediaType, file: item.file})
            }
            const views = []
            for (const item of manifest.views) {
                const found = await accept(item.file, MAX_FILE_BYTES)
                if (!found) continue
                let data
                try {
                    data = await readView(found.path, found.info)
                } catch (error) {
                    problems.push(item.file + " is " + (error instanceof EvidenceError ? error.message : "unreadable") + "; view left out")
                    continue
                }
                const problem = viewProblem(item.kind, data)
                if (problem) {
                    problems.push(item.file + ": " + problem + "; view left out")
                    continue
                }
                const out = {kind: item.kind, label: item.label, href: href(item.file), bytes: found.info.size}
                views.push(out)
                downloads.set(out.href, {path: found.path, bytes: found.info.size, mediaType: "application/json", file: item.file,
                    data: found.info.size <= MAX_INLINE_VIEW_BYTES ? data : undefined})
            }
            test.files = files
            test.views = views
            test.evidence = {id, reason: manifest.reason, problems}
        } catch (error) {
            if (test && !test.evidence) {
                test.files = []
                test.views = []
                test.evidence = {id, problems: ["The evidence was left out: " +
                    (error instanceof EvidenceError ? error.message : "it could not be read")]}
            }
        }
    }
    return downloads
}
