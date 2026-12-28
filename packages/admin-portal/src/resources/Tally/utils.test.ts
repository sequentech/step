// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ICountingAlgorithm} from "@sequentech/ui-core"
import type {Sequent_Backend_Contest} from "@/gql/graphql"
import {
    ETallyKeyRestoreEligibility,
    ITallyExecutionStatus,
    ITallyTrusteeStatus,
} from "@/types/ceremonies"
import {
    comesAfter,
    contestsWithSeveralRecords,
    convertContestsArray,
    convertSequentContestToIContest,
    getTallyKeyRestoreEligibility,
    laterRecordsOf,
    resolutionPanelLists,
    orderItemsByIds,
    parseProcessResults,
    parseResultAnnotations,
    tallyResolutionInputs,
} from "./utils"

jest.mock("@sequentech/ui-core", () =>
    jest.requireActual("../../../../ui-core/src/types/CoreTypes")
)

describe("getTallyKeyRestoreEligibility", () => {
    it.each([ITallyExecutionStatus.STARTED, ITallyExecutionStatus.CONNECTED])(
        "allows a waiting trustee while the tally accepts keys (%s)",
        (executionStatus) => {
            expect(
                getTallyKeyRestoreEligibility(ITallyTrusteeStatus.WAITING, executionStatus)
            ).toBe(ETallyKeyRestoreEligibility.ALLOWED)
        }
    )

    it.each([
        ITallyExecutionStatus.NOT_STARTED,
        ITallyExecutionStatus.IN_PROGRESS,
        ITallyExecutionStatus.AWAITING_INPUT,
        ITallyExecutionStatus.SUCCESS,
        ITallyExecutionStatus.CANCELLED,
    ])("denies key restoration while the tally is %s", (executionStatus) => {
        expect(getTallyKeyRestoreEligibility(ITallyTrusteeStatus.WAITING, executionStatus)).toBe(
            ETallyKeyRestoreEligibility.DENIED
        )
    })

    it.each([undefined, null])(
        "denies key restoration while the tally status is unknown (%s)",
        (executionStatus) => {
            expect(
                getTallyKeyRestoreEligibility(ITallyTrusteeStatus.WAITING, executionStatus)
            ).toBe(ETallyKeyRestoreEligibility.DENIED)
        }
    )

    it("denies a trustee whose key is already restored", () => {
        expect(
            getTallyKeyRestoreEligibility(
                ITallyTrusteeStatus.CUSTODY_CONFIRMED,
                ITallyExecutionStatus.STARTED
            )
        ).toBe(ETallyKeyRestoreEligibility.DENIED)
    })

    it("denies a user who is absent from the tally ceremony", () => {
        expect(getTallyKeyRestoreEligibility(null, ITallyExecutionStatus.STARTED)).toBe(
            ETallyKeyRestoreEligibility.DENIED
        )
    })
})

describe("orderItemsByIds", () => {
    const items = [
        {id: "election-1", name: "Election 1"},
        {id: "election-2", name: "Election 2"},
    ]

    it("uses the supplied snapshot order without mutating the source", () => {
        expect(orderItemsByIds(items, ["election-2", "election-1"]).map((item) => item.id)).toEqual(
            ["election-2", "election-1"]
        )
        expect(items.map((item) => item.id)).toEqual(["election-1", "election-2"])
    })

    it("returns an empty selection when snapshot IDs are unavailable", () => {
        expect(orderItemsByIds(items, [])).toEqual([])
    })

    it("ignores unknown and duplicate snapshot IDs", () => {
        expect(
            orderItemsByIds(items, [
                "election-2",
                "unknown-election",
                "election-2",
                "election-1",
            ]).map((item) => item.id)
        ).toEqual(["election-2", "election-1"])
    })
})

describe("tally contest conversion", () => {
    const contest: Sequent_Backend_Contest = {
        id: "contest-1",
        tenant_id: "tenant-1",
        election_event_id: "event-1",
        election_id: "election-1",
        candidates: [],
        candidates_aggregate: {nodes: []},
        min_votes: 0,
        max_votes: 2,
        winning_candidates_num: 1,
        is_encrypted: true,
        description: "Choose two representatives",
        voting_type: "non-preferential",
        counting_algorithm: "plurality-at-large",
        created_at: "2026-01-01T00:00:00Z",
        presentation: '{"i18n":{"en":{"name":"Council"}}}',
    }

    it("preserves contest identity, limits and metadata while decoding presentation JSON", () => {
        expect(convertSequentContestToIContest(contest)).toEqual({
            id: "contest-1",
            tenant_id: "tenant-1",
            election_event_id: "event-1",
            election_id: "election-1",
            candidates: [],
            min_votes: 0,
            max_votes: 2,
            winning_candidates_num: 1,
            is_encrypted: true,
            description: "Choose two representatives",
            voting_type: "non-preferential",
            counting_algorithm: "plurality-at-large",
            created_at: "2026-01-01T00:00:00Z",
            presentation: {i18n: {en: {name: "Council"}}},
        })
        expect(contest.presentation).toBe('{"i18n":{"en":{"name":"Council"}}}')
    })

    it.each([null, undefined])("normalizes absent nullable fields (%s)", (absent) => {
        expect(
            convertSequentContestToIContest({
                ...contest,
                min_votes: absent,
                max_votes: absent,
                winning_candidates_num: absent,
                is_encrypted: absent,
                description: absent,
                voting_type: absent,
                counting_algorithm: absent,
                created_at: absent,
                presentation: absent,
            })
        ).toEqual({
            id: "contest-1",
            tenant_id: "tenant-1",
            election_event_id: "event-1",
            election_id: "election-1",
            candidates: [],
            min_votes: 0,
            max_votes: 0,
            winning_candidates_num: 0,
            is_encrypted: false,
            description: undefined,
            voting_type: undefined,
            counting_algorithm: undefined,
            created_at: undefined,
            presentation: undefined,
        })
    })

    it("preserves the supplied contest order and accepts an empty collection", () => {
        expect(
            convertContestsArray([{...contest, id: "contest-2"}, contest]).map(({id}) => id)
        ).toEqual(["contest-2", "contest-1"])
        expect(convertContestsArray([])).toEqual([])
    })

    it("rejects malformed presentation JSON instead of silently dropping it", () => {
        expect(convertSequentContestToIContest(contest).presentation).toEqual({
            i18n: {en: {name: "Council"}},
        })
        expect(() =>
            convertSequentContestToIContest({...contest, presentation: '{"i18n":'})
        ).toThrow(SyntaxError)
    })
})

describe("tally result annotations", () => {
    const annotations = {process_results: {round_count: 1, rounds: []}}

    it("accepts both JSON text and decoded annotations", () => {
        expect(parseResultAnnotations('{"process_results":{"round_count":1,"rounds":[]}}')).toEqual(
            annotations
        )
        expect(parseResultAnnotations(annotations)).toEqual(annotations)
    })

    it.each([undefined, null, "", "{", "null", '"text"', "42", "false"])(
        "returns no annotations for absent, malformed or scalar input (%s)",
        (input) => {
            expect(parseResultAnnotations(input)).toBeNull()
        }
    )

    it("exposes the instant-runoff process results", () => {
        expect(
            parseProcessResults(
                '{"process_results":{"round_count":1,"rounds":[]}}',
                ICountingAlgorithm.INSTANT_RUNOFF
            )
        ).toEqual({round_count: 1, rounds: []})
    })

    it.each([undefined, null, "{", "{}", '{"process_results":null}'])(
        "returns no process results for missing or invalid annotations (%s)",
        (input) => {
            expect(parseProcessResults(input, ICountingAlgorithm.INSTANT_RUNOFF)).toBeNull()
        }
    )

    it("preserves process results for another counting algorithm", () => {
        const log = jest.spyOn(console, "log").mockImplementation(() => undefined)
        try {
            expect(
                parseProcessResults(
                    '{"process_results":{"ties":["alice","bob"]}}',
                    ICountingAlgorithm.PLURALITY_AT_LARGE
                )
            ).toEqual({ties: ["alice", "bob"]})
        } finally {
            log.mockRestore()
        }
    })
})

describe("tallyResolutionInputs", () => {
    // Ada, Bo and Cy tie for two seats of the mayor contest: one record per seat.
    const records = [
        {id: "seat-2", contest_id: "mayor"},
        {id: "seat-1", contest_id: "mayor"},
        {id: "council-tie", contest_id: "council"},
        {id: "no-contest", contest_id: null},
    ]

    it("names the record of each decision, so a seat other than the latest can be revised", () => {
        expect(tallyResolutionInputs({"seat-1": "cy", "council-tie": "di"}, records)).toEqual([
            {contest_id: "mayor", selected_candidate_id: "cy", resolution_id: "seat-1"},
            {contest_id: "council", selected_candidate_id: "di", resolution_id: "council-tie"},
        ])
    })

    it("decides both seats of one contest separately", () => {
        expect(tallyResolutionInputs({"seat-1": "cy", "seat-2": "ada"}, records)).toEqual([
            {contest_id: "mayor", selected_candidate_id: "ada", resolution_id: "seat-2"},
            {contest_id: "mayor", selected_candidate_id: "cy", resolution_id: "seat-1"},
        ])
    })

    it("skips undecided records, unknown records and records without a contest", () => {
        expect(
            tallyResolutionInputs({"seat-2": "", "gone": "bo", "no-contest": "bo"}, records)
        ).toEqual([])
    })

    it("finds the contests with a record per seat", () => {
        expect(contestsWithSeveralRecords(records)).toEqual(new Set(["mayor"]))
        expect(contestsWithSeveralRecords(records.slice(1))).toEqual(new Set())
    })
})

describe("resolutionPanelLists", () => {
    // Ada, Bo and Cy tied for two seats of the mayor contest. The first seat
    // went to Ada and the second to Bo; revising the first seat for Cy set the
    // second seat's decision aside, and the rerun waits for Ada or Bo.
    const records = [
        {id: "seat-1", contest_id: "mayor", status: "resolved", created_at: "2026-01-01T10:00"},
        {id: "seat-2", contest_id: "mayor", status: "superseded", created_at: "2026-01-01T10:05"},
        {id: "seat-2b", contest_id: "mayor", status: "pending", created_at: "2026-01-01T10:10"},
        {id: "council", contest_id: "council", status: "resolved", created_at: "2026-01-01T09:00"},
        {id: "old", contest_id: "council", status: "superseded", created_at: "2026-01-01T08:00"},
    ]

    it("lists a superseded decision as superseded, never as a live one", () => {
        const lists = resolutionPanelLists(records)
        expect(lists.pending.map((r) => r.id)).toEqual(["seat-2b"])
        // The first seat stays revisable while the second waits.
        expect(lists.resolved.map((r) => r.id)).toEqual(["seat-1", "council"])
        expect(lists.superseded.map((r) => r.id)).toEqual(["seat-2", "old"])
    })

    it("lists the resolved seats again once nothing waits", () => {
        const done = records.map((r) => (r.id === "seat-2b" ? {...r, status: "resolved"} : r))
        const lists = resolutionPanelLists(done)
        expect(lists.pending).toEqual([])
        expect(lists.resolved.map((r) => r.id)).toEqual(["seat-2b", "seat-1", "council"])
        expect(lists.superseded.map((r) => r.id)).toEqual(["seat-2", "old"])
    })

    it("lets an earlier seat be revised while a later seat waits", () => {
        const lists = resolutionPanelLists(records)
        const first = lists.resolved.find((r) => r.id === "seat-1")!
        // Revising it sets the waiting seat aside; a superseded record is already aside.
        expect(laterRecordsOf(records, first).map((r) => r.id)).toEqual(["seat-2b"])
        expect(tallyResolutionInputs({"seat-1": "ada"}, records)).toEqual([
            {contest_id: "mayor", selected_candidate_id: "ada", resolution_id: "seat-1"},
        ])
        const council = lists.resolved.find((r) => r.id === "council")!
        expect(laterRecordsOf(records, council)).toEqual([])
    })

    it("never submits a decision on a superseded record", () => {
        expect(tallyResolutionInputs({"seat-2": "bo", "seat-2b": "ada"}, records)).toEqual([
            {contest_id: "mayor", selected_candidate_id: "ada", resolution_id: "seat-2b"},
        ])
    })
})

describe("comesAfter", () => {
    const seat = (id: string, created_at: string, tied: string[], round?: number) => ({
        id,
        contest_id: "mayor",
        status: "resolved",
        created_at,
        resolution_data: {round_number: round ?? null, tied_candidate_ids: tied},
    })

    it("orders by creation time first", () => {
        const first = seat("b", "2026-01-01T10:00:00Z", ["ada", "bo"])
        const second = seat("a", "2026-01-01T10:05:00Z", ["ada", "bo", "cy"])
        expect(comesAfter(second, first)).toBe(true)
        expect(comesAfter(first, second)).toBe(false)
    })

    it("orders records of the same instant, or without a time, as the count does", () => {
        for (const at of ["2026-01-01T10:00:00Z", ""]) {
            const first = seat("z-seat-1", at, ["ada", "bo", "cy"])
            const second = seat("a-seat-2", at, ["bo", "cy"])
            expect(comesAfter(second, first)).toBe(true)
            expect(comesAfter(first, second)).toBe(false)
            const round2 = seat("r2", at, ["ada", "bo"], 2)
            const round3 = seat("r3", at, ["ada", "bo"], 3)
            expect(comesAfter(round3, round2)).toBe(true)
            expect(comesAfter(first, round3)).toBe(true)
            // The ids break what the count leaves equal, one way only.
            const twin = seat("y", at, ["ada", "bo", "cy"])
            expect(comesAfter(first, twin)).not.toBe(comesAfter(twin, first))
        }
    })
})
