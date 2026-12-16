// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {
    EMBED_PROTOCOL,
    EMBED_TENANT,
    EmbedMessageError,
    PreviewScreen,
    SCREEN_CLASS,
    embedMessage,
    EmbedMessageType,
    isCallMessage,
    readShowMessage,
    replyTarget,
    screenOf,
    tenantOf,
} from "./protocol"

const style = (election: string, area: string) => ({
    id: `${election}-${area}`,
    tenant_id: "tenant",
    election_id: election,
    election_event_id: "event",
    area_id: area,
    contests: [],
})

const document = {
    ballot_styles: [style("e1", "north"), style("e2", "north"), style("e1", "south")],
    elections: [{id: "e1"}, {id: "e2"}],
    election_event: {id: "event", tenant_id: "tenant"},
    support_materials: [],
    documents: [],
}

const show = (fields: Record<string, unknown> = {}) => ({
    protocol: EMBED_PROTOCOL,
    version: 2,
    type: "show",
    document,
    areaId: "north",
    screen: "vote",
    ...fields,
})

const issuesOf = (message: unknown) => {
    try {
        readShowMessage(message)
    } catch (error) {
        return (error as EmbedMessageError).issues
    }
    return []
}

it("reads a show message and opens the area's first election by default", () => {
    const request = readShowMessage(show({language: "es"}))
    expect(request).toMatchObject({
        areaId: "north",
        electionId: "e1",
        screen: PreviewScreen.VOTE,
        language: "es",
    })
    expect(readShowMessage(show({electionId: "e2"}))?.electionId).toBe("e2")
})

it("fills in the lists the publication preview may leave out", () => {
    const {support_materials, documents, ...rest} = document
    const request = readShowMessage(show({document: rest}))
    expect(request?.document.support_materials).toEqual([])
    expect(request?.document.documents).toEqual([])
})

it("ignores other messages and refuses another version", () => {
    expect(readShowMessage({protocol: "other", type: "show"})).toBeUndefined()
    expect(readShowMessage({...show(), type: "shown"})).toBeUndefined()
    expect(readShowMessage("text")).toBeUndefined()
    expect(issuesOf(show({version: 1}))).toEqual(["version: expected 2, found 1"])
})

it("names every problem of a malformed show message", () => {
    const issues = issuesOf(
        show({
            areaId: "west",
            screen: "audit",
            channel: "telephone",
            electionId: "",
            document: {...document, elections: "none", election_event: {}},
        })
    )
    expect(issues).toEqual(
        expect.arrayContaining([
            expect.stringContaining("screen: this release's preview opens start, vote, review"),
            expect.stringContaining("channel:"),
            expect.stringContaining("electionId: expected a non-empty string"),
            expect.stringContaining("document.elections: expected a list of objects"),
            "document.election_event: expected a row with an id",
            'areaId: no ballot style of the document is for area "west"',
        ])
    )
    expect(issuesOf(show({electionId: "e3"}))).toEqual([
        'electionId: area north has no ballot for election "e3"',
    ])
    expect(issuesOf(show({document: {...document, ballot_styles: [{area_id: "north"}]}}))).toEqual(
        expect.arrayContaining([
            "document.ballot_styles[0].election_id: expected a non-empty string",
            "document.ballot_styles[0].contests: expected a list",
        ])
    )
})

it("recognises a call, which this release refuses", () => {
    expect(isCallMessage({protocol: EMBED_PROTOCOL, version: 2, type: "call"})).toBe(true)
    expect(isCallMessage(show())).toBe(false)
})

it("replies in the protocol, to any origin when the parent's is opaque", () => {
    expect(embedMessage({type: EmbedMessageType.READY})).toEqual({
        protocol: EMBED_PROTOCOL,
        version: 2,
        type: "ready",
    })
    expect(replyTarget("null")).toBe("*")
    expect(replyTarget("")).toBe("*")
    expect(replyTarget("https://explorer.example")).toBe("https://explorer.example")
})

it("names the screen of a route and the tenant of a document", () => {
    expect(screenOf("/tenant/t/event/e/election/x/review")).toBe(PreviewScreen.REVIEW)
    expect(screenOf("/tenant/t/event/e/election/x/audit")).toBeUndefined()
    expect(tenantOf(readShowMessage(show())!.document)).toBe("tenant")
    expect(
        tenantOf({...document, election_event: {id: "event"}, ballot_styles: [style("e1", "a")]})
    ).toBe("tenant")
    expect(tenantOf({...document, election_event: {id: "event"}, ballot_styles: []})).toBe(
        EMBED_TENANT
    )
})

it("finds each screen by the class its route draws", () => {
    expect(SCREEN_CLASS[PreviewScreen.START]).toBe("start-screen")
    expect(SCREEN_CLASS[PreviewScreen.VOTE]).toBe("voting-screen")
    expect(SCREEN_CLASS[PreviewScreen.REVIEW]).toBe("review-screen")
})
