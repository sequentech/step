// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {UPLOADING_PROGRESS} from "@/resources/Tasks/__stories__/TasksFixture"
import {TaskProgressPanel} from "./TaskProgress"

const LABEL = "Generate Ballot Publication"

const meta = {
    title: "Admin/Components/TaskProgressPanel",
    component: TaskProgressPanel,
    args: {
        status: ETaskExecutionStatus.IN_PROGRESS,
        progress: UPLOADING_PROGRESS,
        label: LABEL,
    },
    argTypes: {status: {control: "select", options: Object.values(ETaskExecutionStatus)}},
} satisfies Meta<typeof TaskProgressPanel>
export default meta
type Story = StoryObj<typeof meta>

export const Running: Story = {
    parameters: {widgets: ["TaskProgressBar"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("Uploading ballot files")).toBeVisible()
        await expect(canvas.getByText("47%")).toBeVisible()
        await expect(canvas.getByText("38,400 of 154,000 files")).toBeVisible()
        expect(canvas.getByRole("progressbar", {name: LABEL})).toHaveAttribute(
            "aria-valuenow",
            "47"
        )
    },
}

/** The bar stays where the task failed, instead of moving. */
export const Failed: Story = {
    args: {status: ETaskExecutionStatus.FAILED},
    play: async ({canvasElement}) => {
        expect(within(canvasElement).getByRole("progressbar", {name: LABEL})).toHaveAttribute(
            "aria-valuenow",
            "47"
        )
    },
}
