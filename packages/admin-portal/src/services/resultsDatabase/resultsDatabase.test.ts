// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {createDatabaseFile} from "@/__mocks__/resultsDatabase"
import {openResultsDatabase, ResultsDatabase} from "./resultsDatabase"
import {FIRST_REQUEST_SIZE} from "./resultsFile"
import {Answer, createResultsReader, Question} from "./resultsReader"

const mockStored = new Map<string, Uint8Array>()
const mockStore = {
    get: jest.fn(async (_store: string, documentId: string) => mockStored.get(documentId)),
    put: jest.fn(async (_store: string, bytes: Uint8Array, documentId: string) => {
        mockStored.set(documentId, bytes)
    }),
}
jest.mock("idb", () => ({openDB: async () => mockStore}))

const AREAS = "CREATE TABLE area AS SELECT 'one' AS id UNION ALL SELECT 'two';"
const MANY_BYTES = `CREATE TABLE filler AS SELECT randomblob(${3 * FIRST_REQUEST_SIZE});`
const READABLE_IN_PARTS = "PRAGMA user_version = 1;"
const LARGE_PAGES = "PRAGMA page_size = 65536;"

const workers: ResultsWorker[] = []

/** Runs what the worker runs, in this process. */
class ResultsWorker {
    onmessage: (event: {data: Answer}) => void = () => undefined
    onerror: (event: {message?: string}) => void = () => undefined
    answer = createResultsReader()
    questions: Question[] = []
    terminate = jest.fn()

    constructor() {
        workers.push(this)
    }

    async postMessage(question: Question) {
        this.questions.push(question)
        this.onmessage({data: await this.answer(question)})
    }
}

/** Every request to the storage of the documents, as the link and its range. */
const requests: string[] = []
const linksThatExpired = new Set<string>()

const storeDocument = (bytes: Uint8Array, canSendParts = true) => {
    const send = (link: string, range?: string | null) => {
        requests.push(range ? `${link} ${range}` : link)
        if (linksThatExpired.has(link)) return {status: 403, body: new Uint8Array()}
        if (!range || !canSendParts) return {status: 200, body: bytes}

        const [first, last] = (range.match(/\d+/g) ?? []).map(Number)
        return {status: 206, body: bytes.slice(first, last + 1)}
    }

    global.fetch = jest.fn(async (link, init) => {
        const {status, body} = send(String(link), new Headers(init?.headers).get("Range"))
        return new Response(body.slice().buffer, {status})
    })
    global.XMLHttpRequest = class {
        link = ""
        range = ""
        status = 0
        response = new ArrayBuffer(0)
        open(_method: string, link: string) {
            this.link = link
        }
        setRequestHeader(_name: string, value: string) {
            this.range = value
        }
        send() {
            const {status, body} = send(this.link, this.range)
            this.status = status
            this.response = body.slice().buffer
        }
    } as unknown as typeof XMLHttpRequest
}

let linkCount = 0
const getLink = jest.fn(async () => `link-${++linkCount}`)

const open = () => {
    const {signal} = new AbortController()
    return openResultsDatabase("document", getLink, signal)
}

const readAreas = (database: ResultsDatabase, signal = new AbortController().signal) =>
    database.query("SELECT id FROM area WHERE id <> ? ORDER BY id DESC", ["none"], signal)

const areas = [{id: "two"}, {id: "one"}]

beforeEach(() => {
    jest.clearAllMocks()
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    jest.spyOn(console, "warn").mockImplementation(() => undefined)
    mockStored.clear()
    linksThatExpired.clear()
    requests.length = 0
    workers.length = 0
    linkCount = 0
    global.Worker = ResultsWorker as unknown as typeof Worker
})

test("a database that the browser has asks for no link", async () => {
    mockStored.set("document", await createDatabaseFile(AREAS))
    storeDocument(new Uint8Array())

    expect(await readAreas(await open())).toEqual(areas)
    expect(getLink).not.toHaveBeenCalled()
    expect(requests).toEqual([])
})

test("a small database arrives with one request and stays in the browser", async () => {
    const bytes = await createDatabaseFile(AREAS)
    storeDocument(bytes)

    expect(await readAreas(await open())).toEqual(areas)
    expect(requests).toEqual([`link-1 bytes=0-${FIRST_REQUEST_SIZE - 1}`])
    expect(mockStored.get("document")).toEqual(bytes)
})

test("a large database prepared for it is read in parts, which don't stay", async () => {
    storeDocument(await createDatabaseFile(LARGE_PAGES + READABLE_IN_PARTS + MANY_BYTES + AREAS))

    expect(await readAreas(await open())).toEqual(areas)
    expect(getLink).toHaveBeenCalledTimes(1)
    expect(requests.length).toBeGreaterThan(1)
    expect(requests.every((request) => request.includes("bytes="))).toBe(true)
    expect(mockStore.put).not.toHaveBeenCalled()
})

test.each<[string, string, boolean]>([
    ["a large database of an earlier tally", MANY_BYTES + AREAS, true],
    ["a storage that only sends whole files", READABLE_IN_PARTS + MANY_BYTES + AREAS, false],
])("%s: the whole file is downloaded and stays", async (_, sql, canSendParts) => {
    const bytes = await createDatabaseFile(sql)
    storeDocument(bytes, canSendParts)

    expect(await readAreas(await open())).toEqual(areas)
    // Much faster than comparing them with toEqual.
    expect(Buffer.from(bytes).equals(mockStored.get("document")!)).toBe(true)
})

test.each<[string, (bytes: Uint8Array) => Promise<Response>]>([
    ["a browser that can't request a part", () => Promise.reject(new TypeError("Failed to fetch"))],
    [
        "a storage that sends less than it was asked for",
        async (bytes) => new Response(bytes.slice(0, 1000).buffer, {status: 206}),
    ],
])("%s: the whole file is downloaded", async (_, requestPart) => {
    const bytes = await createDatabaseFile(READABLE_IN_PARTS + MANY_BYTES + AREAS)
    storeDocument(bytes)
    const {fetch} = global
    global.fetch = jest.fn((link, init) => (init ? requestPart(bytes) : fetch(link)))

    expect(await readAreas(await open())).toEqual(areas)
    expect(requests).toEqual(["link-1"])
})

test("a database that doesn't fit in the browser's store is still read", async () => {
    storeDocument(await createDatabaseFile(AREAS))
    mockStore.put.mockRejectedValueOnce(new Error("QuotaExceededError"))

    expect(await readAreas(await open())).toEqual(areas)
})

test("a failed download gives an error and closes the worker", async () => {
    storeDocument(await createDatabaseFile(AREAS))
    linksThatExpired.add("link-1")

    await expect(open()).rejects.toThrow("status 403")
    expect(workers[0].terminate).toHaveBeenCalled()
    expect(mockStored.size).toBe(0)
})

test("a query continues with a new link when the earlier one has expired", async () => {
    storeDocument(await createDatabaseFile(READABLE_IN_PARTS + MANY_BYTES + AREAS))
    const database = await open()
    linksThatExpired.add("link-1")

    expect(await readAreas(database)).toEqual(areas)
    expect(getLink).toHaveBeenCalledTimes(2)
})

test("a query gives an error when the new link fails too", async () => {
    storeDocument(await createDatabaseFile(READABLE_IN_PARTS + MANY_BYTES + AREAS))
    const database = await open()
    linksThatExpired.add("link-1").add("link-2")

    await expect(readAreas(database)).rejects.toThrow("disk I/O error")
    expect(await readAreas(database)).toEqual(areas)
    expect(getLink).toHaveBeenCalledTimes(3)
})

test("an error in a query asks for no link, and the next query works", async () => {
    storeDocument(await createDatabaseFile(AREAS))
    const database = await open()
    const {signal} = new AbortController()

    await expect(database.query("SELECT * FROM missing", [], signal)).rejects.toThrow(
        "no such table: missing"
    )
    expect(await readAreas(database)).toEqual(areas)
    expect(getLink).toHaveBeenCalledTimes(1)
})

test("queries wait for the earlier one, and those aborted meanwhile don't run", async () => {
    storeDocument(await createDatabaseFile(AREAS))
    const database = await open()
    const [{questions}] = workers
    questions.length = 0
    const aborted = new AbortController()

    const first = readAreas(database)
    const second = readAreas(database, aborted.signal)
    const third = readAreas(database)
    aborted.abort()

    await expect(second).rejects.toThrow("aborted")
    expect(await first).toEqual(areas)
    expect(await third).toEqual(areas)
    expect(questions).toHaveLength(2)
})

test("aborting while it opens closes the worker, and later it doesn't", async () => {
    storeDocument(await createDatabaseFile(AREAS))
    const opening = new AbortController()
    openResultsDatabase("document", getLink, opening.signal)
    opening.abort()
    expect(workers[0].terminate).toHaveBeenCalled()

    const later = new AbortController()
    await openResultsDatabase("document", getLink, later.signal)
    later.abort()
    expect(workers[1].terminate).not.toHaveBeenCalled()
})

test.each([
    ["doesn't run", {message: "Unexpected token '<'"}, "Unexpected token '<'"],
    ["doesn't load", {}, "Failed to load the worker"],
])("a worker that %s gives an error with a message", async (_, event, message) => {
    global.Worker = class extends ResultsWorker {
        async postMessage() {
            this.onerror(event)
        }
    } as unknown as typeof Worker

    await expect(open()).rejects.toThrow(message)
})
