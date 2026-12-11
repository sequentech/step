// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The Review step's check of a generated publication against the event's
// signed configuration, before keys: it publishes nothing, and the draft is
// shown as not for voting.
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, within} from "storybook/test"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {IDesignPublishResult, IDesignReview} from "@/queries/CheckBallotPublicationDesign"
import {DesignReview} from "./DesignReview"

interface Scenario {
    review: IDesignReview | null
    loading: boolean
    failed: boolean
    onCheck: () => void
    onDesignPublish?: () => void
    designPublishing?: boolean
    designPublishResult?: IDesignPublishResult | null
    designPublishFailed?: string | null
}

const MISMATCH =
    "the ballot of North in officers is not the approved design: its digest is 1f…, and the signed configuration says 9c…"

const draft = (overrides: Partial<IDesignReview> = {}): IDesignReview => ({
    ballot_publication_id: "44444444-4444-4444-8444-444444444441",
    published: false,
    official_keys: false,
    signed: {
        external_id: "ov-2028",
        revision: 3,
        manifest_sha256: "ab".repeat(32),
        approved: true,
        mismatches: [],
    },
    ...overrides,
})

const meta = {
    title: "Admin/Publish/DesignReview",
    component: DesignReview,
    args: {review: null, loading: false, failed: false, onCheck: fn()},
    argTypes: {review: {control: "object"}},
    render: (args) => <DesignReview {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

/** Before a check, only the button shows; clicking it asks for one. */
export const NotCheckedYet: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Check approved design"}))
        await expect(args.onCheck).toHaveBeenCalledOnce()
        await expect(canvas.queryByText("Not for voting")).not.toBeInTheDocument()
    },
}

/**
 * The "Not for voting" notice. The story frame has another status region
 * (the router's "Current location"), so it is found by its title.
 */
const notForVoting = (canvasElement: HTMLElement) =>
    within(canvasElement).getByText("Not for voting").closest('[role="status"]')

/** The approved design before the keys ceremony: for design review only. */
export const ApprovedBeforeKeys: Story = {
    args: {review: draft()},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("Approved design")).toBeVisible()
        await expect(
            canvas.getByText("Every ballot is the design approved in signed revision 3.")
        ).toBeVisible()
        await expect(canvas.getByText("Not for voting")).toBeVisible()
        await expect(notForVoting(canvasElement)).toHaveTextContent("no official election keys")
    },
}

/** An unsigned edit: each ballot named, and a new signed revision asked for. */
export const NotTheApprovedDesign: Story = {
    args: {
        review: draft({
            signed: {
                external_id: "ov-2028",
                revision: 3,
                manifest_sha256: "ab".repeat(32),
                approved: false,
                mismatches: [MISMATCH],
            },
        }),
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("Not the approved design")).toBeVisible()
        await expect(canvas.getByText(MISMATCH)).toBeVisible()
        await expect(canvas.getByText("Not for voting")).toBeVisible()
    },
}

/** Official keys, not yet published: still not for voting. */
export const OfficialKeysNotPublished: Story = {
    args: {review: draft({official_keys: true})},
    play: async ({canvasElement}) => {
        await expect(notForVoting(canvasElement)).toHaveTextContent("isn't published")
    },
}

/** An event that wasn't imported from a signed configuration. */
export const Unsigned: Story = {
    args: {review: draft({signed: null})},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText(/no approved design to compare with/)).toBeVisible()
    },
}

/** A failed check says so and can be retried. */
export const CheckFailed: Story = {
    args: {failed: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("The design couldn't be checked.")).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Check approved design"})).toBeEnabled()
    },
}

/** While checking, the button waits. */
export const Checking: Story = {
    args: {loading: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("button", {name: "Check approved design"})).toBeDisabled()
    },
}

/** An approved design can be design published by whoever may publish. */
export const DesignPublishOffered: Story = {
    args: {review: draft(), onDesignPublish: fn()},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Design publish (not for voting)"}))
        await expect(args.onDesignPublish).toHaveBeenCalledOnce()
    },
}

/** A design that isn't approved is never offered for Design Publish. */
export const DesignPublishNotOfferedForAnUnapprovedDesign: Story = {
    args: {
        review: draft({
            signed: {
                external_id: "ov-2028",
                revision: 3,
                manifest_sha256: "ab".repeat(32),
                approved: false,
                mismatches: [MISMATCH],
            },
        }),
        onDesignPublish: fn(),
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            canvas.queryByRole("button", {name: "Design publish (not for voting)"})
        ).not.toBeInTheDocument()
    },
}

/** Design published: recorded, and still not for voting. */
export const DesignPublished: Story = {
    args: {
        review: draft(),
        onDesignPublish: fn(),
        designPublishResult: {
            ballot_publication_id: "44444444-4444-4444-8444-444444444441",
            design_published: true,
            for_voting: false,
            signing_request: null,
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("Design published — not for voting")).toBeVisible()
        await expect(canvas.getByText("Not for voting")).toBeVisible()
        await expect(
            canvas.queryByRole("button", {name: "Design publish (not for voting)"})
        ).not.toBeInTheDocument()
    },
}

/** Publish's rule needs signatures: Design Publish waits for them. */
export const DesignPublishWaitsForSignatures: Story = {
    args: {
        review: draft(),
        onDesignPublish: fn(),
        designPublishResult: {
            ballot_publication_id: "44444444-4444-4444-8444-444444444441",
            design_published: false,
            for_voting: false,
            signing_request: {id: "request", code: "AB12-CD34", required: 2},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText(/AB12-CD34/)).toBeVisible()
    },
}
