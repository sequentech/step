// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    EPublicBallotLookupError,
    EPublicBallotLookupStatus,
    lookUpPublicBallot,
    normalizeBallotId,
    publicBallotLookupUrl,
} from "./publicBallotLookup"

const BALLOT_ID = "0123456789abcdef".repeat(4)
const REQUEST = {
    harvestUrl: "http://harvest.example",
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

describe("publicBallotLookupUrl", () => {
    it.each(["http://harvest.example", "http://harvest.example/", " http://harvest.example// "])(
        "joins %p with the endpoint path",
        (base) => {
            expect(publicBallotLookupUrl(base)).toBe(
                "http://harvest.example/api/public/locate-ballot"
            )
        }
    )

    it("keeps a base path", () => {
        expect(publicBallotLookupUrl("https://host/harvest/")).toBe(
            "https://host/harvest/api/public/locate-ballot"
        )
    })
})

describe("lookUpPublicBallot", () => {
    it("posts the identifiers without credentials", async () => {
        const fetchMock = respond(200, {status: "found"})
        global.fetch = fetchMock

        await lookUpPublicBallot(REQUEST)

        expect(fetchMock).toHaveBeenCalledTimes(1)
        const [url, init] = fetchMock.mock.calls[0]
        expect(url).toBe("http://harvest.example/api/public/locate-ballot")
        expect(init.method).toBe("POST")
        expect(init.credentials).toBe("omit")
        expect(init.headers).toEqual({"Content-Type": "application/json"})
        expect(JSON.parse(init.body)).toEqual({
            tenant_id: "tenant-1",
            election_event_id: "event-1",
            election_id: "election-1",
            ballot_id: BALLOT_ID,
        })
    })

    it.each([
        ["found", EPublicBallotLookupStatus.FOUND],
        ["not-found", EPublicBallotLookupStatus.NOT_FOUND],
    ])("reads status %p", async (status, expected) => {
        global.fetch = respond(200, {status})
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({status: expected})
    })

    it("treats a malformed request as invalid", async () => {
        global.fetch = respond(400, {error: "bad request"})
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({
            error: EPublicBallotLookupError.INVALID_REQUEST,
        })
    })

    it.each([429, 500, 503, 404])("treats HTTP %p as unavailable", async (status) => {
        global.fetch = respond(status)
        await expect(lookUpPublicBallot(REQUEST)).resolves.toEqual({
            error: EPublicBallotLookupError.UNAVAILABLE,
        })
    })

    it.each([
        ["an unknown status", {status: "in-the-tally"}],
        ["no status", {}],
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
