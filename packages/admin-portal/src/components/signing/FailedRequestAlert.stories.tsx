// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A signing request whose signatures are all in but whose action did not run:
// the reasons the action was refused, or, without them, that the log has the
// details. SigningRequestPanel shows it on a failed request.
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {FailedRequestAlert} from "./FailedRequestAlert"

interface Scenario {
    /** The request's execution result, as the signing service records it. */
    result: Record<string, unknown> | null
}

const REFUSED = "All signatures are in, but the action was refused:"
const FAILED = "All signatures are in, but the action failed. The log has the details."

const meta = {
    title: "Admin/Signing/FailedRequestAlert",
    component: FailedRequestAlert,
    args: {
        result: {
            error: {
                code: "tally-invalid",
                message: "The action could not run.",
                reasons: [
                    "The election event is not locked down.",
                    "The ballot publication changed after it was requested.",
                ],
            },
        },
    },
    argTypes: {result: {control: "object"}},
    render: ({result}) => <FailedRequestAlert result={result} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const reasonsShown = (alert: HTMLElement) =>
    within(alert)
        .getAllByRole("listitem")
        .map((item) => item.textContent)

/** The action was refused: each reason, in the order the service gave them. */
export const Refused: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const alert = canvas.getByTestId("signing-request-refused")
        await expect(alert).toHaveTextContent(REFUSED)
        await expect(reasonsShown(alert)).toEqual([
            "The election event is not locked down.",
            "The ballot publication changed after it was requested.",
        ])
        // The code and message are for the log, not the administrator.
        expect(canvas.queryByText(/tally-invalid|could not run/)).toBeNull()
    },
}

/** A reason that is not text, or is blank, is left out; the rest are listed. */
export const UnreadableReasonsLeftOut: Story = {
    args: {
        result: {error: {reasons: ["", 42, null, "The Post's voting is not open."]}},
    },
    play: async ({canvasElement}) => {
        const alert = within(canvasElement).getByTestId("signing-request-refused")
        await expect(reasonsShown(alert)).toEqual(["The Post's voting is not open."])
    },
}

/** The action failed without reasons: the alert says so, and keeps the raw error out. */
export const FailedWithoutReasons: Story = {
    args: {result: {error: "Synthetic action failure"}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("alert")).toHaveTextContent(FAILED)
        expect(canvas.queryByTestId("signing-request-refused")).toBeNull()
        expect(canvas.queryByText("Synthetic action failure")).toBeNull()
    },
}

/** Reasons that are all unreadable read as a failure, not as an empty refusal. */
export const NoReadableReasons: Story = {
    args: {result: {error: {code: "tally-invalid", reasons: ["", 7]}}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("alert")).toHaveTextContent(FAILED)
        expect(canvas.queryByRole("list")).toBeNull()
    },
}

/** No execution result recorded: the same failure, pointing at the log. */
export const NoResult: Story = {
    args: {result: null},
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByRole("alert")).toHaveTextContent(FAILED)
    },
}
