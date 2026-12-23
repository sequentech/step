// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {InclusionLookup, InclusionScope} from "@/services/TallyBallotInclusion"
import {TallyBallotInclusion} from "./TallyBallotInclusion"

const SESSION = "5a4b3c2d-1e0f-4a9b-8c7d-6e5f4a3b2c1d"
const KEY = "tally.publicVerification.inclusion"

/** A synthetic printed Ballot ID, as a voter would type it from a receipt. */
const TYPED_BALLOT_ID = "ftbe mhrx"
const BALLOT_ID = "FTBE-MHRX"
/** A synthetic full ballot hash, 64 hex digits, as a receipt signs it. */
const BALLOT_HASH = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"

/**
 * The platform's answer to one question: its reply, a failed request, or a
 * reply that never arrives.
 */
type Answer = {reply: unknown} | {fails: string} | {pending: true}

interface Scenario {
    /** A tally's inputs are final once it has finished. */
    finished: boolean
    /** What the platform answers. */
    answer: Answer
    /** No lookup is given: the widget's default, which has no evidence. */
    withoutLookup: boolean
}

let boundary: ReturnType<typeof graphqlBoundary>
/** Every question the widget asked the platform. */
let asked: Array<InclusionScope & {ballotId: string}>

const lookupOf =
    (answer: Answer): InclusionLookup =>
    async (query) => {
        asked.push(query)
        if ("fails" in answer) throw new Error(answer.fails)
        if ("pending" in answer) return new Promise<never>(() => undefined)
        return answer.reply
    }

function Fixture({finished, answer, withoutLookup}: Scenario) {
    return (
        <AdminStoryProvider boundary={boundary}>
            <TallyBallotInclusion
                electionEventId={EVENT_ID}
                tallySessionId={SESSION}
                finished={finished}
                lookup={withoutLookup ? undefined : lookupOf(answer)}
            />
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Tally/TallyBallotInclusion",
    component: TallyBallotInclusion,
    args: {finished: true, answer: {reply: {status: "included"}}, withoutLookup: false},
    beforeEach: () => {
        // The widget asks through its lookup only: no request leaves it.
        boundary = graphqlBoundary({})
        asked = []
    },
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const field = (canvasElement: HTMLElement) =>
    within(canvasElement).getByLabelText(i18n.t(`${KEY}.ballotId`))

/** Types the reference and submits it with Enter, as from the keyboard. */
const ask = async (canvasElement: HTMLElement, typed: string) => {
    await userEvent.type(field(canvasElement), typed)
    await userEvent.keyboard("{Enter}")
}

const verdict = (canvasElement: HTMLElement, key: string) =>
    within(canvasElement).findByText(i18n.t(`${KEY}.${key}`))

const question = (ballotId: string) => ({
    electionEventId: EVENT_ID,
    tallySessionId: SESSION,
    ballotId,
})

export const IncludedByBallotId: Story = {
    args: {
        // Anything else the answer carries is never shown.
        answer: {reply: {status: "included", voter: "Ada Lovelace", choices: ["Candidate A"]}},
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText(i18n.t(`${KEY}.description`))).toBeVisible()
        await ask(canvasElement, TYPED_BALLOT_ID)
        await expect(await verdict(canvasElement, "included")).toBeVisible()
        // The Ballot ID is asked in its canonical form, in this tally only.
        expect(asked).toEqual([question(BALLOT_ID)])
        expect(canvas.queryByText(/Ada Lovelace|Candidate A/)).toBeNull()
        expect(boundary.calls).toEqual([])
    },
}

export const IncludedByFullBallotHash: Story = {
    play: async ({canvasElement}) => {
        // Pasted in upper case with the whitespace a copy brings.
        await ask(canvasElement, `  ${BALLOT_HASH.toUpperCase()} `)
        await expect(await verdict(canvasElement, "included")).toBeVisible()
        await expect(field(canvasElement)).toHaveValue(`  ${BALLOT_HASH.toUpperCase()} `)
        expect(asked).toEqual([question(BALLOT_HASH)])
    },
}

export const AbsentFromCompleteInputs: Story = {
    args: {answer: {reply: {status: "absent"}}},
    play: async ({canvasElement}) => {
        await ask(canvasElement, BALLOT_ID)
        await expect(await verdict(canvasElement, "absent")).toBeVisible()
        expect(within(canvasElement).queryByText(i18n.t(`${KEY}.included`))).toBeNull()
        expect(asked).toEqual([question(BALLOT_ID)])
    },
}

export const SealedWithoutBallotBoxSeal: Story = {
    args: {answer: {reply: {status: "unavailable", reason: "sealed"}}},
    play: async ({canvasElement}) => {
        await ask(canvasElement, BALLOT_HASH)
        await expect(await verdict(canvasElement, "unavailable.sealed")).toBeVisible()
    },
}

export const IncompleteRunEvidence: Story = {
    args: {answer: {reply: {status: "unavailable", reason: "incomplete"}}},
    play: async ({canvasElement}) => {
        await ask(canvasElement, BALLOT_ID)
        await expect(await verdict(canvasElement, "unavailable.incomplete")).toBeVisible()
    },
}

export const UnrecognizedAnswerFailsClosed: Story = {
    // An answer the widget does not know exactly never reads as included.
    args: {answer: {reply: {status: "included-maybe"}}},
    play: async ({canvasElement}) => {
        await ask(canvasElement, BALLOT_ID)
        await expect(await verdict(canvasElement, "unavailable.error")).toBeVisible()
        expect(within(canvasElement).queryByText(i18n.t(`${KEY}.included`))).toBeNull()
    },
}

export const BallotHashPrefixIsNoReference: Story = {
    play: async ({canvasElement}) => {
        // A prefix of the hash, or a hash one digit short, is never asked.
        await ask(canvasElement, BALLOT_HASH.slice(0, 12))
        await expect(await verdict(canvasElement, "malformed")).toBeVisible()
        await userEvent.clear(field(canvasElement))
        await ask(canvasElement, BALLOT_HASH.slice(1))
        await expect(await verdict(canvasElement, "malformed")).toBeVisible()
        expect(asked).toEqual([])
    },
}

export const LookupFails: Story = {
    args: {answer: {fails: "the platform did not answer"}},
    play: async ({canvasElement}) => {
        await ask(canvasElement, BALLOT_ID)
        await expect(await verdict(canvasElement, "unavailable.error")).toBeVisible()
        expect(within(canvasElement).queryByText(/did not answer/)).toBeNull()
    },
}

export const Checking: Story = {
    args: {answer: {pending: true}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await ask(canvasElement, BALLOT_ID)
        await expect(await verdict(canvasElement, "checking")).toBeVisible()
        await expect(canvas.getByRole("button", {name: i18n.t(`${KEY}.check`)})).toBeDisabled()
    },
}

export const NoInclusionEvidence: Story = {
    // Without the platform's check, the widget never affirms nor denies.
    args: {withoutLookup: true},
    play: async ({canvasElement}) => {
        await ask(canvasElement, BALLOT_ID)
        await expect(await verdict(canvasElement, "unavailable.no_evidence")).toBeVisible()
        expect(asked).toEqual([])
    },
}

export const TallyNotFinished: Story = {
    args: {finished: false},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(field(canvasElement)).toBeDisabled()
        await expect(canvas.getByRole("button", {name: i18n.t(`${KEY}.check`)})).toBeDisabled()
        expect(asked).toEqual([])
    },
}
