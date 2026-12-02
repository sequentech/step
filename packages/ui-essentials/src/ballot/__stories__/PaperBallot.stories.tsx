// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useMemo, useState} from "react"
import {Box} from "@mui/material"
import {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {
    ECandidatesLayout,
    ICandidate,
    IContest,
    IDecodedVoteChoice,
    IDecodedVoteContest,
} from "@sequentech/ui-core"

import {Question} from "../Question"
import {BallotEngine, BallotEngineProvider} from "../engine"
import {BallotSelectionPort, BallotSelectionProvider} from "../selection"
import {IBallotStyle} from "../types"
import {withCatalogue} from "./catalogue"

/**
 * Contests drawn with `presentation.candidates_layout = "paper-grid"`.
 *
 * Fictional names, in the shape of a large national ballot: a 66-candidate contest
 * choosing 12, and a 203-option contest choosing one. Resize to a phone to see the
 * grid fold to two columns.
 */

const SURNAMES = [
    "Alonzo",
    "Alvarez",
    "Andrada",
    "Angeles",
    "Aquino",
    "Aragon",
    "Bautista",
    "Belmonte",
    "Bernardo",
    "Blanco",
    "Cabrera",
    "Calderon",
    "Campos",
    "Canlas",
    "Castillo",
    "Castro",
    "Chua",
    "Cruz",
    "David",
    "De Guzman",
    "De Leon",
    "Del Rosario",
]
const GIVEN_NAMES = ["Amado", "Beatriz", "Carlo"]

const candidate = (contestId: string, id: string, name: string, order: number): ICandidate =>
    ({
        id,
        contest_id: contestId,
        name,
        description: "",
        presentation: {sort_order: order},
    }) as unknown as ICandidate

const senatorCandidates = (): Array<ICandidate> =>
    GIVEN_NAMES.flatMap((given, round) =>
        SURNAMES.map((surname, index) => {
            const order = round * SURNAMES.length + index
            return candidate("senator", `senator-${order}`, `${surname}, ${given} (IND)`, order)
        })
    )

const partyListCandidates = (): Array<ICandidate> =>
    Array.from({length: 203}, (_, index) =>
        candidate(
            "party-list",
            `party-${index}`,
            `Samahan ${String(index + 1).padStart(3, "0")}`,
            index
        )
    )

const paperContest = (
    id: string,
    name: string,
    maxVotes: number,
    candidates: Array<ICandidate>
): IContest =>
    ({
        id,
        election_id: "election",
        name,
        description: "",
        min_votes: 0,
        max_votes: maxVotes,
        winning_candidates_num: maxVotes,
        counting_algorithm: "plurality-at-large",
        candidates,
        presentation: {candidates_layout: ECandidatesLayout.PAPER_GRID},
    }) as unknown as IContest

const ballotStyleFor = (contest: IContest): IBallotStyle =>
    ({
        id: "style",
        election_id: "election",
        election_event_id: "event",
        tenant_id: "tenant",
        area_id: "area",
        ballot_eml: {
            id: "style",
            tenant_id: "tenant",
            election_event_id: "event",
            election_id: "election",
            area_id: "area",
            contests: [contest],
            election_event_presentation: {},
            election_presentation: {},
        },
    }) as unknown as IBallotStyle

const engine: BallotEngine = {
    sortCandidatesInContest: (candidates) =>
        [...candidates].sort(
            (a, b) => (a.presentation?.sort_order ?? 0) - (b.presentation?.sort_order ?? 0)
        ),
    isPreferential: () => false,
    checkIsBlank: (contest) => contest.choices.every((choice) => choice.selected < 0),
    getWriteInAvailableCharacters: () => 0,
    isEligibleAcclaimedCandidate: () => true,
}

const emptyMarks = (contest: IContest, selected: Array<string>): IDecodedVoteContest =>
    ({
        contest_id: contest.id,
        is_explicit_invalid: false,
        choices: contest.candidates.map((option) => ({
            id: option.id,
            selected: selected.includes(option.id) ? 0 : -1,
            write_in_text: "",
        })),
        invalid_errors: [],
        invalid_alerts: [],
    }) as unknown as IDecodedVoteContest

interface PaperBallotStoryProps {
    contest: IContest
    selected: Array<string>
    isReview: boolean
}

const PaperBallotStory: React.FC<PaperBallotStoryProps> = ({contest, selected, isReview}) => {
    const ballotStyle = useMemo(() => ballotStyleFor(contest), [contest])
    const [marks, setMarks] = useState<IDecodedVoteContest>(() => emptyMarks(contest, selected))
    const port: BallotSelectionPort = {
        contest: () => marks,
        choice: (_style, _contest, candidateId) =>
            marks.choices.find((choice) => choice.id === candidateId),
        setChoice: ({voteChoice}) =>
            setMarks((current) => ({
                ...current,
                choices: current.choices.map((choice: IDecodedVoteChoice) =>
                    choice.id === voteChoice.id ? {...choice, ...voteChoice} : choice
                ),
            })),
        setBlank: () => undefined,
        setInvalid: () => undefined,
        reset: () =>
            setMarks((current) => ({
                ...current,
                choices: current.choices.map((choice: IDecodedVoteChoice) => ({
                    ...choice,
                    selected: -1,
                })),
            })),
        isVoted: () => false,
        imageBaseUrl: "",
    }
    return (
        <BallotEngineProvider engine={engine}>
            <BallotSelectionProvider port={port}>
                <Box component="main" sx={{backgroundColor: "#ffffff", padding: "0 0 16px"}}>
                    <Question
                        ballotStyle={ballotStyle}
                        question={contest}
                        isReview={isReview}
                        errorSelectionState={[]}
                        setDecodedContests={() => undefined}
                    />
                </Box>
            </BallotSelectionProvider>
        </BallotEngineProvider>
    )
}

const meta: Meta<typeof PaperBallotStory> = {
    title: "ballot/PaperBallot",
    component: PaperBallotStory,
    parameters: {backgrounds: {default: "white"}},
    decorators: [withCatalogue],
}

export default meta

type Story = StoryObj<typeof PaperBallotStory>

const SENATOR_SELECTION = [
    "senator-0",
    "senator-4",
    "senator-9",
    "senator-17",
    "senator-22",
    "senator-30",
    "senator-38",
    "senator-41",
    "senator-50",
    "senator-57",
    "senator-61",
    "senator-65",
]

/** Sixty-six candidates, twelve to choose: four columns of seventeen. */
export const Senator66: Story = {
    args: {
        contest: paperContest("senator", "Senator", 12, senatorCandidates()),
        selected: SENATOR_SELECTION,
        isReview: false,
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getAllByRole("checkbox")).toHaveLength(66)
        const unmarked = canvas.getByRole("checkbox", {name: /^2\. Alvarez, Amado/})
        await userEvent.click(unmarked)
        await expect(unmarked).toBeChecked()
        await userEvent.click(unmarked)
        await expect(unmarked).not.toBeChecked()
    },
}

/** Two hundred and three options, one to choose: the densest rows. */
export const PartyList203: Story = {
    args: {
        contest: paperContest("party-list", "Party List", 1, partyListCandidates()),
        selected: ["party-118"],
        isReview: false,
    },
}

/** The review screen keeps the paper look and the ballot numbers of what was marked. */
export const Senator66Review: Story = {
    args: {
        contest: paperContest("senator", "Senator", 12, senatorCandidates()),
        selected: SENATOR_SELECTION,
        isReview: true,
    },
}

/** The portrait shows inline; candidate information opens without changing a vote. */
export const CandidateDetails: Story = {
    args: {
        contest: paperContest("details", "Candidates", 1, [
            {
                ...candidate("details", "alice", "Alice", 0),
                description: "A candidate statement",
                presentation: {
                    urls: [
                        {
                            title: "Photo",
                            url: "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='64' height='64'%3E%3Crect width='64' height='64' fill='%23888'/%3E%3C/svg%3E",
                            is_image: true,
                        },
                        {title: "URL", url: "https://example.com/alice", is_image: false},
                    ],
                },
            },
        ]),
        selected: [],
        isReview: false,
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const mark = canvas.getByRole("checkbox", {name: "1. Alice"})
        const details = canvasElement.querySelector("details")!
        const summary = details.querySelector("summary")!
        const portrait = canvasElement.querySelector(".paper-candidate-portrait")!
        await expect(portrait).toBeVisible()
        await expect(portrait.closest("details")).toBeNull()
        await userEvent.click(summary)
        await expect(details).toHaveAttribute("open")
        await expect(canvas.getByText("A candidate statement")).toBeVisible()
        await expect(canvas.getByRole("link", {name: "More information 1. Alice"})).toHaveAttribute(
            "href",
            "https://example.com/alice"
        )
        await expect(mark).not.toBeChecked()
        await userEvent.click(summary)
        await expect(details).not.toHaveAttribute("open")
        mark.focus()
        await userEvent.keyboard(" ")
        await expect(mark).toBeChecked()
    },
}

const PORTRAIT_URL =
    "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='40' height='60'%3E%3Crect width='40' height='60' fill='%23888'/%3E%3C/svg%3E"

/** Long names, every one with a photo; some also carry a statement or a link. */
const portraitCandidates = (): Array<ICandidate> =>
    SURNAMES.slice(0, 8).map((surname, index) => ({
        ...candidate(
            "portraits",
            `portrait-${index}`,
            `${surname}, ${GIVEN_NAMES[index % 3]}`,
            index
        ),
        description: index % 2 === 0 ? "A candidate statement" : "",
        presentation: {
            sort_order: index,
            urls: [
                {title: "Photo", url: PORTRAIT_URL, is_image: true},
                ...(index % 4 === 1
                    ? [{title: "URL", url: "https://example.com/candidate", is_image: false}]
                    : []),
            ],
        },
    })) as unknown as Array<ICandidate>

const centre = (element: Element) => {
    const box = element.getBoundingClientRect()
    return {x: box.left + box.width / 2, y: box.top + box.height / 2}
}

const within1px = (inner: DOMRect, outer: DOMRect) =>
    inner.left >= outer.left - 1 &&
    inner.right <= outer.right + 1 &&
    inner.top >= outer.top - 1 &&
    inner.bottom <= outer.bottom + 1

/**
 * On a touch screen the portrait reflows inside its cell: no sideways scroll,
 * the name keeps room beside it, a tap on the photo lands on the candidate's
 * mark, and a tap on the details opens them without marking.
 */
const playPortraitReflow = async ({canvasElement}: {canvasElement: HTMLElement}) => {
    const grid = canvasElement.querySelector<HTMLElement>(".candidates-paper-grid")!
    const portraits = Array.from(
        canvasElement.querySelectorAll<HTMLImageElement>(".paper-candidate-portrait")
    )
    await expect(portraits).toHaveLength(8)
    await Promise.all(portraits.map((image) => image.decode()))
    await expect(grid.scrollWidth).toBeLessThanOrEqual(grid.clientWidth)
    for (const portrait of portraits) {
        const cell = portrait.closest("li")!
        const name = cell.querySelector(".paper-candidate-name")!
        const box = portrait.getBoundingClientRect()
        await expect(portrait.closest("details")).toBeNull()
        await expect(box.width).toBeGreaterThan(0)
        await expect(within1px(box, cell.getBoundingClientRect())).toBe(true)
        await expect(box.right).toBeLessThanOrEqual(name.getBoundingClientRect().left + 1)
        await expect(name.getBoundingClientRect().right).toBeLessThanOrEqual(
            cell.getBoundingClientRect().right + 1
        )
    }

    const first = portraits[0].closest("li")!
    const mark = first.querySelector<HTMLInputElement>("input[type=checkbox]")!
    const summary = first.querySelector("summary")!
    first.scrollIntoView({block: "center"})
    const photoPoint = centre(portraits[0])
    await expect(document.elementFromPoint(photoPoint.x, photoPoint.y)).toBe(mark)
    const summaryPoint = centre(summary)
    const summaryHit = document.elementFromPoint(summaryPoint.x, summaryPoint.y)
    await expect(summary.contains(summaryHit)).toBe(true)
    await userEvent.click(summary)
    await expect(summary.closest("details")).toHaveAttribute("open")
    await expect(mark).not.toBeChecked()
    await userEvent.click(mark)
    await expect(mark).toBeChecked()
}

const portraitArgs = {
    contest: paperContest("portraits", "Candidates", 2, portraitCandidates()),
    selected: [],
    isReview: false,
}

/** Phone: two columns; each portrait stays inside its cell beside the name. */
export const PortraitsOnPhone: Story = {
    args: portraitArgs,
    globals: {viewport: {value: "iphone12", isRotated: false}},
    play: async (context) => {
        const grid = context.canvasElement.querySelector<HTMLElement>(".candidates-paper-grid")!
        await expect(getComputedStyle(grid).gridTemplateColumns.split(" ")).toHaveLength(2)
        await playPortraitReflow(context)
    },
}

/** iPad, portrait and landscape: the same reflow at tablet widths. */
export const PortraitsOnTablet: Story = {
    args: portraitArgs,
    globals: {viewport: {value: "ipad", isRotated: false}},
    play: playPortraitReflow,
}

export const PortraitsOnTabletLandscape: Story = {
    args: portraitArgs,
    globals: {viewport: {value: "ipad", isRotated: true}},
    play: playPortraitReflow,
}
