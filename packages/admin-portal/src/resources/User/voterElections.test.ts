// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {
    electionAuthorizationKey,
    electionKeysByArea,
    isElectionIdKey,
    listedElectionKeys,
    voterAreaId,
    voterAreaIds,
    voterElectionKeys,
    voterElectionsStatus,
} from "./voterElections"

const AREA_X = "11111111-1111-4111-8111-111111111111"
const AREA_Y = "22222222-2222-4222-8222-222222222222"
const ELECTION_B_ID = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"

// Area X has election A (external ID) and election B (no external ID), the
// latter through two contests. Area Y has election C.
const AREA_ELECTIONS = {
    sequent_backend_area_contest: [
        {area_id: AREA_X, contest: {election_id: "a-id"}},
        {area_id: AREA_X, contest: {election_id: ELECTION_B_ID}},
        {area_id: AREA_X, contest: {election_id: ELECTION_B_ID}},
        {area_id: AREA_Y, contest: {election_id: "c-id"}},
    ],
    sequent_backend_election: [
        {id: "a-id", external_id: "election-a"},
        {id: ELECTION_B_ID, external_id: null},
        {id: "c-id", external_id: "election-c"},
    ],
}
const KEYS_BY_AREA = electionKeysByArea(AREA_ELECTIONS)

describe("electionAuthorizationKey", () => {
    it("is the external ID when the election has one", () => {
        expect(electionAuthorizationKey({id: "a-id", external_id: "election-a"})).toBe("election-a")
    })

    it("is the ID when the external ID is missing or empty", () => {
        expect(electionAuthorizationKey({id: ELECTION_B_ID, external_id: null})).toBe(ELECTION_B_ID)
        expect(electionAuthorizationKey({id: ELECTION_B_ID, external_id: ""})).toBe(ELECTION_B_ID)
        expect(electionAuthorizationKey({id: ELECTION_B_ID})).toBe(ELECTION_B_ID)
    })
})

describe("isElectionIdKey", () => {
    it("accepts UUIDs only", () => {
        expect(isElectionIdKey(ELECTION_B_ID)).toBe(true)
        expect(isElectionIdKey(ELECTION_B_ID.toUpperCase())).toBe(true)
        expect(isElectionIdKey("election-a")).toBe(false)
        expect(isElectionIdKey("")).toBe(false)
    })
})

describe("listedElectionKeys", () => {
    it("is null for a voter without the attribute", () => {
        expect(listedElectionKeys(undefined)).toBeNull()
        expect(listedElectionKeys([])).toBeNull()
    })

    it("is null when there are only null values", () => {
        expect(listedElectionKeys(null)).toBeNull()
        expect(listedElectionKeys([null])).toBeNull()
        expect(listedElectionKeys([null, null])).toBeNull()
    })

    it("skips null values next to listed keys", () => {
        expect(listedElectionKeys(["election-a", null])).toEqual(["election-a"])
        expect(listedElectionKeys([null, ELECTION_B_ID])).toEqual([ELECTION_B_ID])
    })

    it("returns the listed keys once each", () => {
        expect(listedElectionKeys(["election-a", ELECTION_B_ID, "election-a"])).toEqual([
            "election-a",
            ELECTION_B_ID,
        ])
        expect(listedElectionKeys("election-a")).toEqual(["election-a"])
    })
})

describe("voterAreaId and voterAreaIds", () => {
    it("reads the area from the resolved area or the attribute", () => {
        expect(voterAreaId({area: {id: AREA_X}})).toBe(AREA_X)
        expect(voterAreaId({attributes: {"area-id": [AREA_Y]}})).toBe(AREA_Y)
        expect(voterAreaId({attributes: {}})).toBeNull()
        expect(voterAreaId({})).toBeNull()
    })

    it("lists each area of the page once", () => {
        expect(
            voterAreaIds([
                {area: {id: AREA_Y}},
                {area: {id: AREA_X}},
                {attributes: {"area-id": [AREA_X]}},
                {},
            ])
        ).toEqual([AREA_X, AREA_Y])
    })
})

describe("electionKeysByArea", () => {
    it("groups the elections' keys by area, once each", () => {
        expect(KEYS_BY_AREA).toEqual({
            [AREA_X]: ["election-a", ELECTION_B_ID],
            [AREA_Y]: ["election-c"],
        })
    })

    it("skips rows without an area, a contest or a known election", () => {
        expect(
            electionKeysByArea({
                sequent_backend_area_contest: [
                    {area_id: null, contest: {election_id: "a-id"}},
                    {area_id: AREA_X, contest: null},
                    {area_id: AREA_X, contest: {election_id: "other-event-election"}},
                ],
                sequent_backend_election: [{id: "a-id", external_id: "election-a"}],
            })
        ).toEqual({})
    })

    it("is empty before the area's elections load", () => {
        expect(electionKeysByArea(undefined)).toEqual({})
    })
})

describe("voterElectionKeys", () => {
    it("shows the area's elections for a voter without the attribute", () => {
        expect(voterElectionKeys({area: {id: AREA_X}, attributes: {}}, KEYS_BY_AREA)).toEqual([
            "election-a",
            ELECTION_B_ID,
        ])
    })

    it("shows only the listed election when the list also holds a null", () => {
        expect(
            voterElectionKeys(
                {area: {id: AREA_X}, attributes: {"authorized-election-ids": ["election-a", null]}},
                KEYS_BY_AREA
            )
        ).toEqual(["election-a"])
    })

    it("shows the area's elections for a voter with only null values", () => {
        expect(
            voterElectionKeys(
                {area: {id: AREA_Y}, attributes: {"authorized-election-ids": [null]}},
                KEYS_BY_AREA
            )
        ).toEqual(["election-c"])
    })

    it("shows the listed election for a voter authorized by external ID", () => {
        expect(
            voterElectionKeys(
                {area: {id: AREA_X}, attributes: {"authorized-election-ids": ["election-a"]}},
                KEYS_BY_AREA
            )
        ).toEqual(["election-a"])
    })

    it("shows the listed election for a voter authorized by election ID", () => {
        expect(
            voterElectionKeys(
                {area: {id: AREA_X}, attributes: {"authorized-election-ids": [ELECTION_B_ID]}},
                KEYS_BY_AREA
            )
        ).toEqual([ELECTION_B_ID])
    })

    it("shows nothing for an unrestricted voter without an area", () => {
        expect(voterElectionKeys({attributes: {}}, KEYS_BY_AREA)).toEqual([])
        expect(
            voterElectionKeys({area: {id: "unknown-area"}, attributes: {}}, KEYS_BY_AREA)
        ).toEqual([])
    })
})

describe("voterElectionsStatus", () => {
    const unrestricted = {area: {id: AREA_X}, attributes: {}}
    const loading = {loading: true}
    const failed = {loading: false, error: new Error("lookup failed")}
    const loaded = {loading: false, data: AREA_ELECTIONS}

    it("is loading until the area's elections arrive", () => {
        expect(voterElectionsStatus(unrestricted, loading)).toBe("loading")
    })

    it("is an error when the lookup fails", () => {
        expect(voterElectionsStatus(unrestricted, failed)).toBe("error")
    })

    it("is ready once loaded, also while the elections are fetched again", () => {
        expect(voterElectionsStatus(unrestricted, loaded)).toBe("ready")
        expect(voterElectionsStatus(unrestricted, {...loaded, loading: true})).toBe("ready")
    })

    it("doesn't depend on the lookup for listed elections or without an area", () => {
        const listed = {
            area: {id: AREA_X},
            attributes: {"authorized-election-ids": ["election-a"]},
        }
        for (const lookup of [loading, failed]) {
            expect(voterElectionsStatus(listed, lookup)).toBe("ready")
            expect(voterElectionsStatus({attributes: {}}, lookup)).toBe("ready")
        }
    })
})
