/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// `embed.html` talks to the window that frames it (the Election Test Explorer): it says
// `ready`, shows what it is sent, and answers `rendered` once the screens are up or `error`
// with every problem when it cannot show the document. The portal's screens themselves are
// replaced here by a probe that shows what the embed hands them.
import {act, screen, waitFor} from "@testing-library/react"
import {ADMIN_PREVIEW_PROTOCOL, type AdminEventDocument} from "./protocol"

const mockInstallReadOnly = jest.fn()
const mockInitCore = jest.fn()
const mockAdminSchema = jest.fn()
const mockTallyDatabase = jest.fn()
const mockEmbedProps: Array<Record<string, any>> = []

jest.mock("../index.css", () => ({}))
jest.mock("../../public/roboto.css", () => ({}))
jest.mock("./readOnly.css", () => ({}))
jest.mock("../services/i18n", () => ({}))
jest.mock("@sequentech/ui-core", () => ({initCore: () => mockInitCore()}))
jest.mock("virtual:admin-preview-schema", () => ({__esModule: true, default: "SCHEMA"}), {
    virtual: true,
})
jest.mock("sql.js/dist/sql-wasm.wasm?url", () => ({__esModule: true, default: "sql-wasm.wasm"}), {
    virtual: true,
})
jest.mock("./readOnly", () => ({installReadOnly: () => mockInstallReadOnly()}))
jest.mock("./localApollo", () => ({
    adminSchema: (introspection: string) => mockAdminSchema(introspection),
}))
jest.mock("./tallyDatabase", () => ({
    tallyDatabase: (...args: unknown[]) => mockTallyDatabase(...args),
}))
jest.mock("./AdminEmbed", () => {
    const React = require("react")
    return {
        AdminEmbed: (props: Record<string, any>) => {
            mockEmbedProps.push(props)
            const tenant = props.request.data.tenantId
            if (tenant === "crash") throw new Error("The screen broke")
            if (tenant === "slow") return React.createElement("p", null, "still loading")
            return props.request.kind === "tally"
                ? React.createElement("div", {"data-tally-id": props.request.data.tallySession.id})
                : React.createElement(
                      "div",
                      {className: "MuiTabs-root"},
                      React.createElement("button", {role: "tab"}, "Data")
                  )
        },
    }
})

const ORIGIN = "http://explorer.test"
const scope = {tenant_id: "tenant", election_event_id: "event"}
const event = (tenantId = "tenant"): AdminEventDocument => ({
    version: 1,
    tenantId,
    electionEvent: {...scope, id: "event"},
    elections: [{...scope, id: "e1"}],
    contests: [],
    candidates: [],
    areas: [],
    areaContests: [],
})
const tally = {
    version: 1,
    tenantId: "tenant",
    electionEventId: "event",
    tallySession: {...scope, id: "t1"},
    executions: [],
    results: {},
}

const request = (kind: string, data: unknown, version = 1) => ({
    protocol: ADMIN_PREVIEW_PROTOCOL,
    version,
    kind,
    data,
})

let postMessage: jest.SpyInstance
let loadReplies: unknown[]
let consoleError: jest.SpyInstance

/** A message as the framing window sends it. */
const send = async (data: unknown, source: MessageEvent["source"] = window) => {
    await act(async () => {
        window.dispatchEvent(new MessageEvent("message", {data, origin: ORIGIN, source}))
    })
}

const replies = () => postMessage.mock.calls.map(([message, target]) => ({...message, target}))
/** A reply of the embed's, posted to `target`. */
const reply = (type: string, detail?: string, target = ORIGIN) =>
    expect.objectContaining({
        protocol: ADMIN_PREVIEW_PROTOCOL,
        version: 1,
        type,
        target,
        ...(detail === undefined ? {} : {detail}),
    })

beforeAll(async () => {
    document.body.innerHTML = '<div id="root"></div>'
    // Not framed, the embed's host is its own window.
    postMessage = jest.spyOn(window, "postMessage").mockImplementation(() => undefined)
    consoleError = jest.spyOn(console, "error").mockImplementation(() => undefined)
    mockInitCore.mockRejectedValue(new Error("no WebAssembly"))
    mockAdminSchema.mockReturnValue("admin schema")
    await act(async () => {
        require("./index")
    })
    loadReplies = replies()
})

afterAll(() => {
    postMessage.mockRestore()
    consoleError.mockRestore()
})

beforeEach(() => {
    postMessage.mockClear()
    mockEmbedProps.length = 0
})

test("on load it is read-only, says ready to any origin, and waits", () => {
    expect(mockInstallReadOnly).toHaveBeenCalled()
    expect(screen.getByRole("status").textContent).toBe(
        "Waiting for an election event or tally to show"
    )
    // Before it knows who frames it, to any origin.
    expect(loadReplies.length).toBeGreaterThan(0)
    for (const loaded of loadReplies) expect(loaded).toEqual(reply("ready", undefined, "*"))
})

test("a core library that fails to load is logged, not fatal", () => {
    expect(mockInitCore).toHaveBeenCalled()
    expect(consoleError).toHaveBeenCalledWith("sequent-core did not load", expect.any(Error))
    expect(screen.getByRole("status")).toBeTruthy()
})

test("messages from other windows or of other protocols are ignored", async () => {
    await send(request("event", event()), null)
    await send({protocol: "sequent.voter-preview", type: "show"})
    expect(postMessage).not.toHaveBeenCalled()
    expect(screen.getByRole("status")).toBeTruthy()
    expect(mockEmbedProps).toEqual([])
})

test("a malformed document is refused with every problem, to the sender's origin", async () => {
    await send(request("event", {...event(), tenantId: "", elections: [{}]}))
    expect(screen.getByText("The admin portal could not show this document")).toBeTruthy()
    const items = screen.getAllByRole("listitem").map((item) => item.textContent)
    expect(items).toEqual([
        "data.tenantId: expected a non-empty string",
        "data.elections[0]: expected a row with an id",
    ])
    expect(replies()).toEqual([reply("error", items.join("; "))])
    expect(mockEmbedProps).toEqual([])
})

test("an event is shown with its tables and no results database, then reported rendered", async () => {
    await send(request("event", event()))
    expect(screen.queryByText("The admin portal could not show this document")).toBeNull()
    const props = mockEmbedProps[mockEmbedProps.length - 1]
    expect(props.request).toEqual({kind: "event", data: event()})
    expect(props.tables.sequent_backend_election).toEqual([{...scope, id: "e1"}])
    expect(props.introspection).toBe("SCHEMA")
    expect(props.database).toBeUndefined()
    expect(mockTallyDatabase).not.toHaveBeenCalled()
    await waitFor(() => expect(replies()).toContainEqual(reply("rendered", "event")))
})

test("a tally gets its results database, built with the schema and the WebAssembly", async () => {
    const database = {name: "results"}
    mockTallyDatabase.mockResolvedValueOnce(database)
    await send(request("tally", tally))
    expect(mockAdminSchema).toHaveBeenCalledWith("SCHEMA")
    const [tables, schema, wasm] = mockTallyDatabase.mock.calls[0]
    expect(tables.sequent_backend_tally_session).toEqual([tally.tallySession])
    expect(schema).toBe("admin schema")
    expect(wasm).toBe("sql-wasm.wasm")
    const props = mockEmbedProps[mockEmbedProps.length - 1]
    expect(props.request.kind).toBe("tally")
    expect(props.database).toBe(database)
    await waitFor(() => expect(replies()).toContainEqual(reply("rendered", "tally")))
})

test("a results database that cannot be built is an error", async () => {
    mockTallyDatabase.mockRejectedValueOnce(new Error("The WebAssembly did not load"))
    await send(request("tally", tally))
    expect(screen.getByText("The WebAssembly did not load")).toBeTruthy()
    expect(replies()).toEqual([reply("error", "The WebAssembly did not load")])
})

test("a screen that fails is shown as the error and reported, not rendered", async () => {
    await send(request("event", event("crash")))
    expect(screen.getByText("The screen broke")).toBeTruthy()
    expect(replies()).toContainEqual(reply("error", "The screen broke"))
    // The error stays on screen: the screens are never reported rendered.
    await new Promise((resolve) => setTimeout(resolve, 450))
    expect(replies()).not.toContainEqual(expect.objectContaining({type: "rendered"}))
})

test("screens that do not finish within 20 seconds are reported as an error", async () => {
    await send(request("event", event("slow")))
    expect(screen.getByText("still loading")).toBeTruthy()
    const now = Date.now()
    const clock = jest.spyOn(Date, "now").mockReturnValue(now + 20_001)
    try {
        await waitFor(() =>
            expect(replies()).toContainEqual(
                reply("error", "The event screens did not finish rendering")
            )
        )
    } finally {
        clock.mockRestore()
    }
    expect(replies()).not.toContainEqual(expect.objectContaining({type: "rendered"}))
})
