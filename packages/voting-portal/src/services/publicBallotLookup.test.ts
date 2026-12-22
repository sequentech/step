// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {parse} from "graphql"
import {PUBLIC_LOCATE_BALLOT} from "../queries/PublicLocateBallot"
import {
    EPublicBallotLookupError,
    EPublicBallotLookupStatus,
    lookUpPublicBallot,
    normalizeBallotId,
} from "./publicBallotLookup"

const BALLOT_ID = "0123456789abcdef".repeat(4)
const REQUEST = {
    hasuraUrl: "http://hasura.example/v1/graphql",
    tenantId: "tenant-1",
    electionEventId: "event-1",
    electionId: "election-1",
    ballotId: BALLOT_ID,
}

const respond = (status: number, body?: unknown) =>
    jest.fn().mockResolvedValue({
        ok: status >= 200 && status < 300,
        status,
        json: () =>
            body instanceof Error ? Promise.reject(body) : Promise.resolve(body ?? undefined),
    })

const originalFetch = global.fetch

afterEach(() => {
    global.fetch = originalFetch
})

describe("normalizeBallotId", () => {
    it("accepts a whole Ballot ID, trimmed and lowercased", () => {
        expect(normalizeBallotId(`  ${BALLOT_ID.toUpperCase()}\n`)).toBe(BALLOT_ID)
    })

    it.each([
        ["empty", ""],
        ["missing", undefined],
        ["a telephone prefix", "abcd"],
        ["too short", BALLOT_ID.slice(1)],
        ["too long", `${BALLOT_ID}0`],
        ["not hexadecimal", `${BALLOT_ID.slice(1)}g`],
        ["inner spaces", `${BALLOT_ID.slice(0, 32)} ${BALLOT_ID.slice(33)}`],
    ])("rejects %s", (_name, value) => {
        expect(normalizeBallotId(value)).toBeUndefined()
    })
})

const answer = (status: unknown) => ({data: {public_locate_ballot: {status}}})

const refusal = (code: string) => ({errors: [{message: "refused", extensions: {code}}]})

describe("lookUpPublicBallot", () => {
    it("asks Hasura for the action without credentials", async () => {
        const fetchMock = respond(200, answer("found"))
        global.fetch = fetchMock

        await lookUpPublicBallot(REQUEST)

        expect(fetchMock).toHaveBeenCalledTimes(1)
        const [url, init] = fetchMock.mock.calls[0]
        expect(url).toBe("http://hasura.example/v1/graphql")
        expect(init.method).toBe("POST")
        expect(init.credentials).toBe("omit")
        expect(JSON.parse(init.body)).toEqual({
            query: PUBLIC_LOCATE_BALLOT,
            variables: {
                tenant_id: "tenant-1",
                election_event_id: "event-1",
                election_id: "election-1",
                ballot_id: BALLOT_ID,
            },
        })
    })

    it("needs no preflight request", async () => {
        const fetchMock = respond(200, answer("found"))
        global.fetch = fetchMock

        await lookUpPublicBallot(REQUEST)

        const [url, init] = fetchMock.mock.calls[0]
        const {headers} = new Request(url, init)
        expect(Array.from(headers.keys())).toEqual(["content-type"])
        expect(headers.get("content-type")).toMatch(/^text\/plain/)
    })

    it("sends one valid query", () => {
        expect(parse(PUBLIC_LOCATE_BALLOT).definitions).toHaveLength(1)
    })

    it.each([
        ["found", EPublicBallotLookupStatus.FOUND],
        ["not-found", EPublicBallotLookupStatus.NOT_FOUND],
    ])("reads status %p", async (status, expected) => {
        global.fetch = respond(200, answer(status))
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({status: expected})
    })

    it.each([
        ["invalid-request", EPublicBallotLookupError.INVALID_REQUEST],
        ["not-offered", EPublicBallotLookupError.NOT_OFFERED],
    ])("tells the refusal %p apart from an outage", async (code, expected) => {
        global.fetch = respond(200, refusal(code))
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({error: expected})
    })

    it.each(["busy", "internal-error", "unexpected", "validation-failed"])(
        "treats the error %p as unavailable",
        async (code) => {
            global.fetch = respond(200, refusal(code))
            await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({
                error: EPublicBallotLookupError.UNAVAILABLE,
            })
        }
    )

    it.each([429, 500, 503, 404])("treats HTTP %p as unavailable", async (status) => {
        global.fetch = respond(status)
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({
            error: EPublicBallotLookupError.UNAVAILABLE,
        })
    })

    it.each([
        ["an unknown status", answer("in-the-tally")],
        ["no status", {data: {public_locate_ballot: {}}}],
        ["no data", {data: null}],
        ["an error without a code", {errors: [{message: "refused"}]}],
        ["a non-object body", "found"],
        ["a body that is not JSON", new Error("Unexpected token")],
    ])("treats %s as unavailable", async (_name, body) => {
        global.fetch = respond(200, body)
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({
            error: EPublicBallotLookupError.UNAVAILABLE,
        })
    })

    it("treats a network failure as unavailable", async () => {
        global.fetch = jest.fn().mockRejectedValue(new TypeError("Failed to fetch"))
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({
            error: EPublicBallotLookupError.UNAVAILABLE,
        })
    })
})
