// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {describe, expect, it, jest} from "@jest/globals"
import {TFunction} from "i18next"
import {
    EMPTY_RESULTS_DATASET,
    ResultsAreaLookup,
    ResultsManifest,
    ResultsSqliteDataset,
} from "@/types/results"

jest.mock("@sequentech/ui-core", () => ({
    toBCP47: (locale: string) => locale,
    parseEntityPresentation: (value: unknown) => value,
    isTranslatablePresentation: () => true,
    translateFromPresentation: (row: Record<string, unknown>, key: string) => row[key],
    sortByPresentationOrder: (items: unknown[]) => items,
}))

import {readAreas} from "./areas"
import {Cell, fileText, ResultsFileFormat, resultsTable} from "./resultsFile"

const PUBLISHED_AT = "2026-12-29T12:07:32.000913873+00:00"
const EVENT_TEXTS: Record<string, string> = {
    "resultsPortal.areaLookup.level2": "Town",
    "resultsPortal.areaLookup.contestType.mayor": "Mayors",
}
const t = ((key: string, options?: {defaultValue?: string}) =>
    EVENT_TEXTS[key] ?? options?.defaultValue ?? key.split(".").pop()) as TFunction

const manifest = {
    election_ids: ["election"],
    contests: [],
    artifacts: {},
    published_at: PUBLISHED_AT,
} as unknown as ResultsManifest

const [north, , , south] = readAreas([
    ["north", null, "North"],
    ["town-10", 0, "Town 10"],
    ["town-2", 0, "Town 2"],
    ["south", null, "South"],
])

const totals = (contestId: string, voters: number, areaId?: string) => ({
    election_id: "election",
    contest_id: contestId,
    area_id: areaId as string,
    total_votes: voters - 1,
    elegible_census: voters,
    total_blank_votes: 2,
    total_invalid_votes: 3,
})
const votes = (candidateId: string, castVotes: number, areaId?: string) => ({
    election_id: "election",
    contest_id: "contest",
    candidate_id: candidateId,
    area_id: areaId as string,
    cast_votes: castVotes,
})

const dataset: ResultsSqliteDataset = {
    ...EMPTY_RESULTS_DATASET,
    election: [{id: "election", name: "Election"}],
    contest: [{id: "contest", election_id: "election", name: "Contest"}],
    candidate: [
        {id: "ana", contest_id: "contest", name: "Ana"},
        {id: "leo", contest_id: "contest", name: "Leo"},
    ],
    results_contest: [totals("contest", 60)],
    results_contest_candidate: [votes("leo", 20), votes("ana", 30)],
}

const table = (
    changes: Partial<ResultsSqliteDataset> = {},
    areas?: typeof north.inside,
    event: Partial<ResultsManifest> = {},
    texts: Record<string, string> = {}
) =>
    resultsTable({
        manifest: {...manifest, ...event},
        dataset: {...dataset, ...changes},
        electionIds: ["election"],
        areas,
        firstLevel: 1,
        locale: "en",
        t: ((key: string, options?: {defaultValue?: string}) =>
            texts[key] ?? t(key, options)) as TFunction,
    })

describe("resultsTable", () => {
    it("has a row for each candidate", () => {
        expect(table()).toEqual([
            [
                "contest",
                "candidateId",
                "candidate",
                "candidateDescription",
                "castVotes",
                "totalVotesCounted",
                "eligibleVoters",
                "blankVotes",
                "invalidVotes",
                "publishedAt",
            ],
            ["Contest", undefined, "Ana", "", 30, 59, 60, 2, 3, expect.any(String)],
            ["Contest", undefined, "Leo", "", 20, 59, 60, 2, 3, expect.any(String)],
        ])
    })

    it("leaves out the columns that the event gives an empty text", () => {
        const [titles, ana] = table({}, undefined, undefined, {
            "resultsPortal.summary.eligibleVoters": "",
            "resultsPortal.resultsAndParticipation.blankVotes": "",
        })

        expect(titles.slice(4)).toEqual([
            "castVotes",
            "totalVotesCounted",
            "invalidVotes",
            "publishedAt",
        ])
        expect(ana.slice(4)).toEqual([30, 59, 3, expect.any(String)])
    })

    it("has the date of the results with its time zone", () => {
        const date = String(table()[1].at(-1))

        expect(date).toMatch(/^2026-12-\d\d \d\d:\d\d:32[+-]\d\d:\d\d$/)
        expect(new Date(date.replace(" ", "T"))).toEqual(new Date("2026-12-29T12:07:32Z"))
    })

    it("tells apart the elections and types of contests that the event has", () => {
        const [titles, ana, leo] = table(
            {
                contest: [{...dataset.contest[0], type: "mayor"}],
                candidate: [
                    {...dataset.candidate[0], external_id: "A-1", description: "Teacher"},
                    dataset.candidate[1],
                ],
            },
            undefined,
            {
                election_ids: ["election", "other"],
                artifacts: {
                    area_lookup: {contest_types: ["mayor", "governor"]} as ResultsAreaLookup,
                },
            }
        )

        expect(titles.slice(0, 6)).toEqual([
            "election",
            "contestTypes",
            "contest",
            "candidateId",
            "candidate",
            "candidateDescription",
        ])
        expect(ana.slice(0, 6)).toEqual(["Election", "Mayors", "Contest", "A-1", "Ana", "Teacher"])
        expect(leo.slice(2, 6)).toEqual(["Contest", undefined, "Leo", ""])
    })

    describe("by area", () => {
        const areaResults = (votersOfNorth: number) => ({
            candidate: dataset.candidate.slice(0, 1),
            results_area_contest: [
                totals("contest", votersOfNorth, "north"),
                totals("contest", 11, "town-10"),
                totals("contest", 5, "town-2"),
                totals("contest", 9, "south"),
            ],
            results_area_contest_candidate: [
                votes("ana", 0, "north"),
                votes("ana", 10, "town-10"),
                votes("ana", 4, "town-2"),
                votes("ana", 8, "south"),
            ],
        })
        const areasAndVotes = (rows: Cell[][]) =>
            rows.map((row) => [row[1], row[2], row[rows[0].indexOf("castVotes")]])

        it("has the results of each area by name, with a column for each level", () => {
            expect(areasAndVotes(table(areaResults(0), [north, ...north.inside]))).toEqual([
                ["area 1", "Town", "castVotes"],
                ["North", "Town 2", 4],
                ["North", "Town 10", 10],
            ])
        })

        it("has an area that contains others only when it has voters of its own", () => {
            expect(areasAndVotes(table(areaResults(1), [north, ...north.inside]))).toEqual([
                ["area 1", "Town", "castVotes"],
                ["North", undefined, 0],
                ["North", "Town 2", 4],
                ["North", "Town 10", 10],
            ])
        })

        it("keeps an area without voters that contains no others", () => {
            const noVoters = {...totals("contest", 0, "south"), total_votes: 0}
            const rows = table({...areaResults(0), results_area_contest: [noVoters]}, [south])

            expect(rows.length).toBe(2)
        })
    })
})

describe("fileText", () => {
    const rows = [
        ["Name", "Votes"],
        ['Ana "Any", Teacher', 1],
        ["Tab\there", null],
    ]

    it("quotes only what the separator would break", () => {
        expect(fileText(rows, ResultsFileFormat.CSV)).toBe(
            '\uFEFFName,Votes\r\n"Ana ""Any"", Teacher",1\r\nTab\there,'
        )
        expect(fileText(rows, ResultsFileFormat.TXT)).toBe(
            '\uFEFFName\tVotes\r\n"Ana ""Any"", Teacher"\t1\r\n"Tab\there"\t'
        )
    })
})
