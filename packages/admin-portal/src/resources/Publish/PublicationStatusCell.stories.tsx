// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {UPLOADING_PROGRESS} from "@/resources/Tasks/__stories__/TasksFixture"
import {EPublicationStatus} from "@/services/publicationStatus"
import {PublicationStatusCell} from "./PublicationStatusCell"

const meta = {
    title: "Admin/Publish/PublicationStatusCell",
    component: PublicationStatusCell,
    args: {status: EPublicationStatus.PUBLISHED},
    argTypes: {status: {control: "select", options: Object.values(EPublicationStatus)}},
} satisfies Meta<typeof PublicationStatusCell>
export default meta
type Story = StoryObj<typeof meta>

export const Published: Story = {
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByText("Published")).toBeVisible()
    },
}

export const NotPublished: Story = {
    args: {status: EPublicationStatus.NOT_PUBLISHED},
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByText("Not published")).toBeVisible()
    },
}

export const Generating: Story = {
    args: {
        status: EPublicationStatus.GENERATING,
        task: {progress: UPLOADING_PROGRESS, logs: []},
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        expect(canvas.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "47")
        await expect(canvas.getByText("Uploading ballot files · 38,400 of 154,000")).toBeVisible()
    },
}

/** The keyboard reaches the reason too. */
export const Failed: Story = {
    args: {
        status: EPublicationStatus.FAILED,
        task: {
            progress: null,
            logs: [{created_date: "2026-01-19T09:01:00Z", log_text: "No keys ceremony"}],
        },
    },
    play: async ({canvasElement}) => {
        await userEvent.tab()
        expect(within(canvasElement).getByText("Failed")).toHaveFocus()
        await expect(await within(document.body).findByRole("tooltip")).toHaveTextContent(
            "No keys ceremony"
        )
    },
}
