// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useRef, useState} from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {Button} from "@mui/material"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {InclusionLookup, InclusionScope} from "@/services/TallyBallotInclusion"
import {TallyBallotInclusionDrawer} from "./TallyBallotInclusion"

const SESSION = "5a4b3c2d-1e0f-4a9b-8c7d-6e5f4a3b2c1d"
const KEY = "tally.publicVerification.inclusion"
const OPEN = "Open the inclusion check"

/** A synthetic printed Ballot ID, as on a voter's receipt. */
const BALLOT_ID = "FTBE-MHRX"
/** A synthetic full ballot hash, 64 hex digits, as a receipt signs it. */
const BALLOT_HASH = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"

interface Scenario {
    /** Whether the drawer starts open. */
    open: boolean
    /** A tally's inputs are final once it has finished. */
    finished: boolean
    /** The platform's reply to every question. */
    reply: unknown
}

let boundary: ReturnType<typeof graphqlBoundary>
/** Every question the drawer asked the platform. */
let asked: Array<InclusionScope & {ballotId: string}>
/** How many times the drawer asked to be closed. */
let closes: number

const lookupOf =
    (reply: unknown): InclusionLookup =>
    async (query) => {
        asked.push(query)
        return reply
    }

/**
 * The drawer under a button that opens it, as the tally's actions menu does:
 * the opener holds the open state and takes focus back once the drawer has
 * closed, after the render that closes it and never on mount, as
 * `TallyPublicVerification` does.
 */
function Fixture({open: initiallyOpen, finished, reply}: Scenario) {
    const [open, setOpen] = useState(initiallyOpen)
    const opener = useRef<HTMLButtonElement>(null)
    const shown = useRef(false)
    useEffect(() => {
        if (shown.current && !open) opener.current?.focus()
        shown.current = open
    }, [open])
    return (
        <AdminStoryProvider boundary={boundary}>
            <Button ref={opener} onClick={() => setOpen(true)}>
                {OPEN}
            </Button>
            <TallyBallotInclusionDrawer
                open={open}
                onClose={() => {
                    closes += 1
                    setOpen(false)
                }}
                electionEventId={EVENT_ID}
                tallySessionId={SESSION}
                finished={finished}
                lookup={lookupOf(reply)}
            />
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Tally/TallyBallotInclusionDrawer",
    component: TallyBallotInclusionDrawer,
    args: {open: true, finished: true, reply: {status: "included"}},
    beforeEach: () => {
        boundary = graphqlBoundary({})
        asked = []
        closes = 0
    },
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

/** The drawer renders in a portal, outside the story's canvas. */
const page = (canvasElement: HTMLElement) => within(canvasElement.ownerDocument.body)

const drawer = (canvasElement: HTMLElement) =>
    page(canvasElement).findByRole("dialog", {name: i18n.t(`${KEY}.title`)})

const field = (canvasElement: HTMLElement) =>
    page(canvasElement).getByLabelText(i18n.t(`${KEY}.ballotId`))

const question = (ballotId: string) => ({
    electionEventId: EVENT_ID,
    tallySessionId: SESSION,
    ballotId,
})

export const OpenOnTheRightWithFieldFocused: Story = {
    play: async ({canvasElement}) => {
        const dialog = await drawer(canvasElement)
        await expect(dialog).toBeVisible()
        expect(dialog).toHaveAttribute("aria-modal", "true")
        expect(dialog.className).toMatch(/MuiDrawer-paperAnchorRight/)
        await waitFor(() => expect(field(canvasElement)).toHaveFocus())
        // From the keyboard alone: type the receipt's Ballot ID and press Enter.
        await userEvent.keyboard(`${BALLOT_ID}{Enter}`)
        await expect(await within(dialog).findByText(i18n.t(`${KEY}.included`))).toBeVisible()
        expect(asked).toEqual([question(BALLOT_ID)])
        expect(boundary.calls).toEqual([])
    },
}

export const FullBallotHashAbsent: Story = {
    args: {reply: {status: "absent"}},
    play: async ({canvasElement}) => {
        const dialog = await drawer(canvasElement)
        await waitFor(() => expect(field(canvasElement)).toHaveFocus())
        await userEvent.paste(BALLOT_HASH)
        await userEvent.keyboard("{Enter}")
        await expect(await within(dialog).findByText(i18n.t(`${KEY}.absent`))).toBeVisible()
        expect(asked).toEqual([question(BALLOT_HASH)])
    },
}

export const KeyboardOpenEscapeAndForget: Story = {
    args: {open: false},
    play: async ({canvasElement}) => {
        const body = page(canvasElement)
        expect(body.queryByRole("dialog")).toBeNull()
        // Opened from the keyboard: focus the opener and press Enter.
        const opener = within(canvasElement).getByRole("button", {name: OPEN})
        opener.focus()
        await userEvent.keyboard("{Enter}")
        const dialog = await drawer(canvasElement)
        await waitFor(() => expect(field(canvasElement)).toHaveFocus())
        await userEvent.keyboard(`${BALLOT_ID}{Enter}`)
        await expect(await within(dialog).findByText(i18n.t(`${KEY}.included`))).toBeVisible()
        // Escape closes it and focus goes back to the opener.
        await userEvent.keyboard("{Escape}")
        await waitFor(() => expect(body.queryByRole("dialog")).toBeNull())
        expect(closes).toBe(1)
        await waitFor(() => expect(opener).toHaveFocus())
        // Opened again, the question and its verdict are forgotten.
        await userEvent.keyboard("{Enter}")
        const reopened = await drawer(canvasElement)
        await expect(field(canvasElement)).toHaveValue("")
        expect(within(reopened).queryByText(i18n.t(`${KEY}.included`))).toBeNull()
        expect(asked).toEqual([question(BALLOT_ID)])
    },
}

export const CloseButton: Story = {
    play: async ({canvasElement}) => {
        const dialog = await drawer(canvasElement)
        // Open from the start, the drawer leaves the opener alone until it closes.
        const opener = within(canvasElement).getByRole("button", {name: OPEN, hidden: true})
        await waitFor(() => expect(field(canvasElement)).toHaveFocus())
        expect(opener).not.toHaveFocus()
        await userEvent.click(within(dialog).getByRole("button", {name: i18n.t(`${KEY}.close`)}))
        await waitFor(() => expect(page(canvasElement).queryByRole("dialog")).toBeNull())
        expect(closes).toBe(1)
        await waitFor(() => expect(opener).toHaveFocus())
        expect(asked).toEqual([])
    },
}

export const TallyNotFinished: Story = {
    args: {finished: false},
    play: async ({canvasElement}) => {
        const dialog = await drawer(canvasElement)
        await expect(field(canvasElement)).toBeDisabled()
        await expect(
            within(dialog).getByRole("button", {name: i18n.t(`${KEY}.check`)})
        ).toBeDisabled()
    },
}
