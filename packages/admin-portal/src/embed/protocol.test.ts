// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// What the embed accepts from the window that frames it, and every problem it names when a
// document of its protocol cannot be shown.
import {
    ADMIN_PREVIEW_PROTOCOL,
    ADMIN_PREVIEW_VERSION,
    AdminPreviewError,
    EAdminPreviewKind,
    adminPreviewMessage,
    readAdminPreviewMessage,
} from "./protocol"

const message = (kind: unknown, data: unknown) => ({
    protocol: ADMIN_PREVIEW_PROTOCOL,
    version: ADMIN_PREVIEW_VERSION,
    kind,
    data,
})

const issuesOf = (value: unknown): string[] => {
    try {
        readAdminPreviewMessage(value)
    } catch (error) {
        expect(error).toBeInstanceOf(AdminPreviewError)
        expect((error as Error).message).toBe((error as AdminPreviewError).issues.join("; "))
        return (error as AdminPreviewError).issues
    }
    throw new Error("expected the message to be refused")
}

const tally = {
    tenantId: "tenant",
    electionEventId: "event",
    tallySession: {id: "t1"},
    executions: [{id: "x1"}],
    results: {contests: [{id: "rc1"}]},
}

test("replies carry the protocol and its version", () => {
    expect(adminPreviewMessage({type: "rendered", detail: "event"})).toEqual({
        protocol: ADMIN_PREVIEW_PROTOCOL,
        version: 1,
        type: "rendered",
        detail: "event",
    })
})

test("messages of other scripts are not this protocol's", () => {
    expect(readAdminPreviewMessage(null)).toBeUndefined()
    expect(readAdminPreviewMessage("sequent.admin-preview")).toBeUndefined()
    expect(readAdminPreviewMessage([ADMIN_PREVIEW_PROTOCOL])).toBeUndefined()
    expect(readAdminPreviewMessage({protocol: "other", kind: "event"})).toBeUndefined()
})

test("an unknown version or kind is refused before the data is read", () => {
    expect(issuesOf({protocol: ADMIN_PREVIEW_PROTOCOL, kind: "event"})).toEqual([
        "version: expected 1, found nothing",
    ])
    expect(issuesOf(message(undefined, {}))).toEqual([
        "kind: expected event or tally, found nothing",
    ])
})

test("an event that is not an object names each missing part", () => {
    expect(issuesOf(message(EAdminPreviewKind.EVENT, "rows"))).toEqual([
        'data: expected an object, found "rows"',
        "data.electionEvent: expected a row with an id",
        "data.tenantId: expected a non-empty string",
        "data.elections: expected a list of rows, found nothing",
        "data.contests: expected a list of rows, found nothing",
        "data.candidates: expected a list of rows, found nothing",
        "data.areas: expected a list of rows, found nothing",
    ])
})

test("an event's rows need ids, and area contests may be left out", () => {
    const long = "x".repeat(200)
    expect(
        issuesOf(
            message(EAdminPreviewKind.EVENT, {
                tenantId: "tenant",
                electionEvent: {id: ""},
                elections: [{id: "e1"}, null, ["e2"], {id: 3}],
                contests: {id: "c1"},
                candidates: long,
                areas: [],
            })
        )
    ).toEqual([
        "data.electionEvent: expected a row with an id",
        "data.elections[1]: expected a row with an id",
        "data.elections[2]: expected a row with an id",
        "data.elections[3]: expected a row with an id",
        'data.contests: expected a list of rows, found {"id":"c1"}',
        // Long values are cut short.
        `data.candidates: expected a list of rows, found "${"x".repeat(79)}`,
    ])
    const event = {
        tenantId: "tenant",
        electionEvent: {id: "event"},
        elections: [],
        contests: [],
        candidates: [],
        areas: [],
    }
    expect(readAdminPreviewMessage(message(EAdminPreviewKind.EVENT, event))).toEqual({
        kind: EAdminPreviewKind.EVENT,
        data: {...event, version: 1, areaContests: []},
    })
})

test("a tally that is not an object names each missing part", () => {
    expect(issuesOf(message(EAdminPreviewKind.TALLY, 7))).toEqual([
        "data: expected an object, found 7",
        "data.tenantId: expected a non-empty string",
        "data.electionEventId: expected a non-empty string",
        "data.tallySession: expected a row with an id",
        "data.results: expected an object",
        "data.executions: expected a list of rows, found nothing",
    ])
})

test("a tally's result rows and the event rows it carries are checked too", () => {
    expect(
        issuesOf(
            message(EAdminPreviewKind.TALLY, {
                ...tally,
                tallySession: {},
                results: {
                    elections: [{}],
                    contests: "rows",
                    candidates: [{id: "k"}],
                    areas: [null],
                    areaContests: [{id: 1}],
                    areaCandidates: [{}],
                },
                event: {tenantId: "tenant", electionEvent: {id: "event"}},
                elections: [{}],
                areas: "none",
            })
        )
    ).toEqual([
        "data.tallySession: expected a row with an id",
        "data.results.elections[0]: expected a row with an id",
        'data.results.contests: expected a list of rows, found "rows"',
        "data.results.areas[0]: expected a row with an id",
        "data.results.areaContests[0]: expected a row with an id",
        "data.results.areaCandidates[0]: expected a row with an id",
        "data.event.elections: expected a list of rows, found nothing",
        "data.event.contests: expected a list of rows, found nothing",
        "data.event.candidates: expected a list of rows, found nothing",
        "data.event.areas: expected a list of rows, found nothing",
        "data.elections[0]: expected a row with an id",
        'data.areas: expected a list of rows, found "none"',
    ])
})

test("a tally keeps its results event, its event document and the event rows it carries", () => {
    const event = {
        tenantId: "tenant",
        electionEvent: {id: "event"},
        elections: [{id: "e1"}],
        contests: [],
        candidates: [],
        areas: [],
        areaContests: [],
    }
    const request = readAdminPreviewMessage(
        message(EAdminPreviewKind.TALLY, {
            ...tally,
            resultsEvent: {id: "r1"},
            event,
            contests: [{id: "c1"}],
            electionEvent: {id: "event"},
        })
    )
    expect(request).toEqual({
        kind: EAdminPreviewKind.TALLY,
        data: {
            version: 1,
            tenantId: "tenant",
            electionEventId: "event",
            tallySession: {id: "t1"},
            executions: [{id: "x1"}],
            results: {
                elections: [],
                contests: [{id: "rc1"}],
                candidates: [],
                areas: [],
                areaContests: [],
                areaCandidates: [],
            },
            resultsEvent: {id: "r1"},
            event: {...event, version: 1},
            contests: [{id: "c1"}],
            electionEvent: {id: "event"},
        },
    })
    // A results event that is not a row is dropped, not refused.
    const plain = readAdminPreviewMessage(
        message(EAdminPreviewKind.TALLY, {...tally, resultsEvent: "r1", electionEvent: "event"})
    )
    expect(plain?.kind === EAdminPreviewKind.TALLY && plain.data.resultsEvent).toBeUndefined()
    expect(plain?.kind === EAdminPreviewKind.TALLY && plain.data.electionEvent).toBeUndefined()
})
