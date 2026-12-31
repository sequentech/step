// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {afterEach, describe, expect, it, jest} from "@jest/globals"
import {renderToStaticMarkup} from "react-dom/server"
import {ResultsSqliteDataset} from "@/types/results"

let mockEventTexts: Record<string, string> = {}

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => mockEventTexts[key] ?? key.split(".").pop()}),
}))

jest.mock("@sequentech/ui-core", () => ({
    parseEntityPresentation: (value: unknown) => value,
    useNumberFormat: () => ({
        formatNumber: (value: number) => String(value),
        formatPercentage: (value: number) => `${value.toFixed(2)}%`,
    }),
}))

jest.mock("@/services/resultLabels", () => ({
    translatedLabel: (row?: {id?: string}, _locale?: string, _fallback?: string, key = "name") =>
        key === "name" ? row?.id : "",
}))

jest.mock("@/services/resultsOrdering", () => ({
    orderResultCandidates: (dataset: ResultsSqliteDataset) => dataset.candidate,
}))

import {ContestPanel, ElectionPanel} from "./ResultsPanels"

const contestResult = {
    election_id: "election",
    contest_id: "contest",
    elegible_census: 400,
    total_votes: 100,
    total_ballots: 125,
    total_blank_votes: 20,
    total_invalid_votes: 5,
}
const candidateResult = (candidateId: string, castVotes: number) => ({
    contest_id: "contest",
    candidate_id: candidateId,
    cast_votes: castVotes,
})

const dataset = {
    election: [{id: "election"}],
    results_election: [{election_id: "election", elegible_census: 400, total_voters: 100}],
    contest: [{id: "contest", election_id: "election"}],
    candidate: [
        {id: "blank", contest_id: "contest", presentation: {is_explicit_blank: true}},
        {id: "second", contest_id: "contest"},
        {id: "first", contest_id: "contest"},
    ],
    results_contest: [contestResult],
    results_contest_candidate: [
        candidateResult("blank", 20),
        candidateResult("second", 25),
        {...candidateResult("first", 50), winning_position: 1},
    ],
    results_area_contest: [
        {...contestResult, area_id: "empty", elegible_census: 0, total_votes: 0},
        {...contestResult, area_id: "town", elegible_census: 8, total_votes: 6, total_ballots: 0},
    ],
    results_area_contest_candidate: [
        {...candidateResult("first", 1), area_id: "town"},
        {...candidateResult("second", 3), area_id: "town"},
        {...candidateResult("blank", 2), area_id: "town"},
        {...candidateResult("first", 0), area_id: "empty"},
    ],
} as unknown as ResultsSqliteDataset

/** The text of the cells and figures, in the order they are shown. */
const shownTexts = (panel: React.ReactElement): string[] =>
    renderToStaticMarkup(panel)
        .replace(/<style[^>]*>.*?<\/style>/g, "")
        .split(/<[^>]+>/)
        .map((text) => text.trim())
        .filter(Boolean)

const contestPanel = (areaId?: string, results = dataset) =>
    shownTexts(
        <ContestPanel dataset={results} contestId="contest" areaId={areaId} locale="en" />
    ).join(" ")

afterEach(() => {
    mockEventTexts = {}
})

describe("ResultsPanels", () => {
    it("shows the turnout of an election", () => {
        const texts = shownTexts(
            <ElectionPanel dataset={dataset} electionId="election" locale="en" />
        )

        expect(texts.join(" ")).toContain("totalVotesCounted 100 participation 25.00%")
        expect(texts.join(" ")).toContain("eligibleVoters 400")
    })

    it("lists candidates by votes with their share of the votes for candidates", () => {
        const text = contestPanel()

        expect(text).toContain("totalVotesCounted 100 participation 25.00% eligibleVoters 400")
        expect(text).toContain("first winner 50 66.67% second 25 33.33%")
        expect(text).toContain("blankVotes: 20 · invalidVotes: 5")
    })

    it("leaves out the figures that the event gives an empty text", () => {
        mockEventTexts = {
            "resultsPortal.summary.participation": "",
            "resultsPortal.summary.eligibleVoters": "",
            "resultsPortal.resultsAndParticipation.blankVotes": "",
        }

        expect(contestPanel()).toMatch(/totalVotesCounted 100 candidate .* invalidVotes: 5$/)
        expect(contestPanel()).not.toMatch(/400|25\.00%|: 20/)
    })

    it("has no line for the blank and invalid votes when both texts are empty", () => {
        const line = () =>
            renderToStaticMarkup(
                <ContestPanel dataset={dataset} contestId="contest" locale="en" />
            ).includes("seq-results-contest__other-votes")
        expect(line()).toBe(true)

        mockEventTexts = {
            "resultsPortal.resultsAndParticipation.blankVotes": "",
            "resultsPortal.resultsAndParticipation.invalidVotes": "",
        }

        expect(line()).toBe(false)
    })

    it("shows the option to vote blank with its share of all the ballots", () => {
        expect(contestPanel()).toContain("blank 20 16.00%")
    })

    it("uses the votes for that share when there are only votes on paper", () => {
        expect(contestPanel("town")).toContain("blank 2 33.33%")
    })

    it("shows the results of an area, where nobody wins", () => {
        const text = contestPanel("town")

        expect(text).toContain("totalVotesCounted 6 participation 75.00% eligibleVoters 8")
        expect(text).toContain("second 3 75.00%")
        expect(text).toContain("first 1 25.00%")
        expect(text).not.toContain("winner")
    })

    it("shows in every area who won by acclamation, without a vote", () => {
        const contest = [{id: "contest", election_id: "election", is_acclaimed: 1}]

        const text = contestPanel("empty", {...dataset, contest})

        expect(text).toContain("acclamationNote")
        expect(text).toContain("first winner 0")
        expect(text).not.toContain("second winner")
    })

    it("shows zeros where nobody voted and a dash where there is no result", () => {
        const text = contestPanel("empty")

        expect(text).toContain("totalVotesCounted 0 participation 0.00%")
        expect(text).toContain("first 0 0.00%")
        expect(text).toContain("second - -")
    })
})
