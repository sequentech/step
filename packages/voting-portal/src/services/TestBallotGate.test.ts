// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {EVotingStatus} from "@sequentech/ui-core"
import {ETestBallotGate, ITestBallotElection, testBallotGates, testCopyOf} from "./TestBallotGate"

const OPEN = {voting_status: EVotingStatus.OPEN}
const CLOSED = {voting_status: EVotingStatus.CLOSED}

const named = (name: string) => ({i18n: {en: {name}}})

// The published shape: the official Post's external id, and the twin's
// annotation naming it, as the configuration build writes them.
const official = {
    id: "8a3c1d4e-0000-4000-8000-000000000001",
    external_id: "POST-1",
    annotations: {},
    status: OPEN,
    presentation: named("Post 1"),
}
const twin = {
    id: "8a3c1d4e-0000-4000-8000-000000000002",
    external_id: "POST-1:test",
    annotations: {test_copy_of: "POST-1"},
    status: OPEN,
    presentation: named("Post 1 TEST"),
}

const gates = (elections: ITestBallotElection[], cast: string[] = []) =>
    testBallotGates({
        elections,
        eventStatus: OPEN,
        areaPresentation: () => undefined,
        isKiosk: false,
        hasCastVote: (electionId) => cast.includes(electionId),
    })

describe("testCopyOf", () => {
    it("reads the annotation and ignores what isn't a twin's", () => {
        expect(testCopyOf(twin)).toBe("POST-1")
        expect(testCopyOf(official)).toBeUndefined()
        expect(testCopyOf({annotations: {test_copy_of: "  "}})).toBeUndefined()
        expect(testCopyOf({annotations: {test_copy_of: 7}})).toBeUndefined()
        expect(testCopyOf({annotations: null})).toBeUndefined()
    })
})

describe("testBallotGates", () => {
    it("gates the official Post while its open twin's test ballot isn't cast", () => {
        expect(gates([official, twin])).toEqual({
            [official.id]: ETestBallotGate.AWAITING_TEST_BALLOT,
            [twin.id]: ETestBallotGate.NONE,
        })
    })

    it("unlocks the official Post once the test ballot is cast", () => {
        expect(gates([official, twin], [twin.id])[official.id]).toBe(
            ETestBallotGate.TEST_BALLOT_CAST
        )
    })

    it("pairs a twin that names its Post by the Post's id", () => {
        const byId = {...twin, annotations: {test_copy_of: official.id}}
        expect(gates([official, byId])[official.id]).toBe(ETestBallotGate.AWAITING_TEST_BALLOT)
    })

    it("never gates a real Post because TEST is in its name", () => {
        const realTest = {...official, presentation: named("TEST BALLOT POST")}
        const other = {...official, id: "other", external_id: "POST-2"}
        expect(gates([realTest, other])).toEqual({
            [realTest.id]: ETestBallotGate.NONE,
            other: ETestBallotGate.NONE,
        })
    })

    it("still gates with a twin renamed without TEST", () => {
        const renamed = {...twin, presentation: named("Rehearsal")}
        expect(gates([official, renamed])[official.id]).toBe(ETestBallotGate.AWAITING_TEST_BALLOT)
    })

    it("doesn't block the real vote with a listed twin that isn't open", () => {
        const closedTwin = {...twin, status: CLOSED}
        expect(gates([official, closedTwin])[official.id]).toBe(ETestBallotGate.NONE)
        const offline = {...twin, voting_channels: {online: false}}
        expect(gates([official, offline])[official.id]).toBe(ETestBallotGate.NONE)
    })

    it("gates only the Post the twin copies", () => {
        const other = {...official, id: "other", external_id: "POST-2"}
        expect(gates([official, other, twin])).toEqual({
            [official.id]: ETestBallotGate.AWAITING_TEST_BALLOT,
            other: ETestBallotGate.NONE,
            [twin.id]: ETestBallotGate.NONE,
        })
    })

    it("gates nothing when the twin isn't listed", () => {
        expect(gates([official])[official.id]).toBe(ETestBallotGate.NONE)
    })

    it("never locks the voter out of a Post published without its external id", () => {
        const {external_id, ...unnamed} = official
        expect(external_id).toBe(twin.annotations.test_copy_of)
        expect(gates([unnamed, twin])[official.id]).toBe(ETestBallotGate.NONE)
    })
})
