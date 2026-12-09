// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {expect, userEvent, within} from "storybook/test"
import {Meta, StoryObj} from "@storybook/react-vite"
import {INITIAL_VIEWPORTS} from "storybook/viewport"
import ResultsAndParticipation, {
    CandidateResultRow,
    ResultsParticipationSummary,
} from "../TallyResults"

const summary: ResultsParticipationSummary = {
    id: "summary",
    eligibleCensus: 12500,
    totalAuditableVotes: 8750,
    totalAuditableVotesPercent: 0.7,
    totalVotes: 8725,
    totalVotesPercent: 0.698,
    totalValidVotes: 8420,
    totalValidVotesPercent: 0.6736,
    totalInvalidVotes: 305,
    totalInvalidVotesPercent: 0.024399999999999998,
    explicitInvalidVotes: 180,
    explicitInvalidVotesPercent: 0.0144,
    implicitInvalidVotes: 125,
    implicitInvalidVotesPercent: 0.01,
    blankVotes: 540,
    blankVotesPercent: 0.0432,
}

const candidates: CandidateResultRow[] = [
    {
        id: "candidate-1",
        name: "Avery Chen",
        castVotes: 3280,
        castVotesPercent: 0.3895,
        winningPosition: 1,
    },
    {
        id: "candidate-2",
        name: "Marta Alvarez",
        castVotes: 2910,
        castVotesPercent: 0.3456,
        winningPosition: 2,
    },
    {
        id: "candidate-3",
        name: "Nadia Johnson",
        castVotes: 1690,
        castVotesPercent: 0.2007,
        winningPosition: null,
    },
]

const meta: Meta<typeof ResultsAndParticipation> = {
    title: "components/TallyResults/ResultsAndParticipation",
    component: ResultsAndParticipation,
    parameters: {
        backgrounds: {
            default: "white",
        },
        viewport: {
            viewports: INITIAL_VIEWPORTS,
            defaultViewport: "responsive",
        },
    },
    args: {
        chartName: "City Council - District 1",
        summary,
        candidates,
    },
}

export default meta

type Story = StoryObj<typeof ResultsAndParticipation>

export const Base: Story = {}

export const Mobile: Story = {
    parameters: {
        viewport: {
            defaultViewport: "iphone6",
        },
    },
}

export const MissingParticipation: Story = {
    args: {summary: null},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("No items")).toBeVisible()
        const row = canvas.getByRole("row", {name: /Avery Chen/})
        await expect(row).toHaveTextContent("3280")
        await expect(row).toHaveTextContent("38.95%")
    },
}
export const MissingValues: Story = {
    args: {summary: {eligibleCensus: 100}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const row = canvas.getByRole("row", {name: /Total Votes Counted/})
        await expect(
            within(row)
                .getAllByRole("cell")
                .map((cell) => cell.textContent)
        ).toEqual(["-", "-"])
    },
}
export const PreferentialRounds: Story = {
    args: {
        summary: null,
        preferential: true,
        processResults: {
            name_references: candidates.map(({id, name}) => ({id, name})),
            round_count: 5,
            max_rounds: 5,
            rounds: Array.from({length: 5}, (_, index) => ({
                winner: null,
                eliminated_candidates: [],
                active_candidates_count: 3,
                active_ballots_count: 100,
                exhausted_ballots_count: index,
                candidates_wins: Object.fromEntries(
                    candidates.map(({id, name}) => [
                        id,
                        {
                            name,
                            wins: 30 + index,
                            transference: index,
                            percentage: (30 + index) / 100,
                        },
                    ])
                ),
            })),
        },
    },
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("columnheader", {name: /Round 1/})).toBeVisible()
        await expect(canvas.getAllByText("30 (30.00%)", {exact: true})).toHaveLength(3)
        for (let step = 0; step < 3; step++)
            await userEvent.click(canvas.getByRole("button", {name: "Navigate to next rounds"}))
        await expect(canvas.getByRole("columnheader", {name: /Round 5/})).toBeVisible()
        for (let step = 0; step < 3; step++)
            await userEvent.click(canvas.getByRole("button", {name: "Navigate to previous rounds"}))
        await expect(canvas.getByRole("columnheader", {name: /Round 1/})).toBeVisible()
    },
}

// Tagalog has the longest chart labels of the portal's languages; with a long
// contest name and every slice present, the pie legends must still wrap inside
// their cards instead of running over the tables beside them.
export const LongLabels: Story = {
    args: {
        chartName: "Overseas Postal Voting - Senator of the Republic - Melbourne Post",
        summary: {...summary, votesByChannel: {ONLINE: 7900, POSTAL: 600, PAPER: 225}},
        candidates: [
            ...candidates.map((candidate) => ({
                ...candidate,
                name: `${candidate.name} Fernández-Villanueva de los Santos`,
            })),
            ...["Rosario", "Benedicto", "Concepción"].map((name, index) => ({
                id: `candidate-${index + 4}`,
                name: `${name} Maria Dela Cruz-Macapagal y Bautista Kapisanan ng mga Mamamayan`,
                castVotes: 300 - index * 100,
                castVotesPercent: (300 - index * 100) / 8420,
                winningPosition: null,
            })),
        ],
        labels: {
            votesForCandidates: "Mga Boto para sa mga Kandidato",
            blankVotesChart: "Mga Blankong Boto",
            invalidVotes: "Mga Hindi Wastong Boto",
            nonVoters: "Hindi Bumoto",
            channelNames: {
                ONLINE: "Online na Pagboto",
                POSTAL: "Pagboto sa Koreo mula sa Ibang Bansa",
                PAPER: "Papel na Balota",
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("Mga Boto para sa mga Kandidato")).toBeVisible()
        await expect(canvas.getByText("Others")).toBeVisible()
        const panels = canvasElement.querySelectorAll<HTMLElement>(".seq-tally-results-chart-panel")
        await expect(panels.length).toBeGreaterThan(0)
        for (const panel of panels) {
            const bounds = panel.getBoundingClientRect()
            const entries = panel.querySelectorAll<HTMLElement>(
                ".seq-tally-results-pie__legend-item"
            )
            await expect(entries.length).toBeGreaterThan(0)
            for (const entry of entries) {
                const entryBounds = entry.getBoundingClientRect()
                await expect(entryBounds.left).toBeGreaterThanOrEqual(bounds.left)
                await expect(entryBounds.right).toBeLessThanOrEqual(bounds.right)
                await expect(entryBounds.bottom).toBeLessThanOrEqual(bounds.bottom)
            }
            // The card stays in its column, clear of the table beside it.
            const column = panel.parentElement?.getBoundingClientRect()
            await expect(bounds.right).toBeLessThanOrEqual(column?.right ?? bounds.right)
        }
    },
}
