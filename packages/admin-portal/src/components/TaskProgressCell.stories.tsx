// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {UPLOADING_PROGRESS} from "@/resources/Tasks/__stories__/TasksFixture"
import {TaskProgressCell} from "./TaskProgress"

const LABEL = "Generate Ballot Publication"

const meta = {
    title: "Admin/Components/TaskProgressCell",
    component: TaskProgressCell,
    args: {
        status: ETaskExecutionStatus.IN_PROGRESS,
        progress: UPLOADING_PROGRESS,
        label: LABEL,
    },
    argTypes: {status: {control: "select", options: Object.values(ETaskExecutionStatus)}},
} satisfies Meta<typeof TaskProgressCell>
export default meta
type Story = StoryObj<typeof meta>

export const Running: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("Uploading ballot files · 38,400 of 154,000")).toBeVisible()
        expect(canvas.getByRole("progressbar", {name: LABEL})).toHaveAttribute(
            "aria-valuenow",
            "47"
        )
    },
}

/** A running task that reports nothing gets a dash, not an empty bar. */
export const WithoutProgress: Story = {
    args: {progress: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("img")).toHaveTextContent("–")
        expect(canvas.queryByRole("progressbar")).toBeNull()
    },
}
