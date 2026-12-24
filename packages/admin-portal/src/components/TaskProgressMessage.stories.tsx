// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {ETaskProgressState} from "@/services/taskProgress"
import {TaskProgressMessage} from "./TaskProgress"

const SUMMARY = "Uploading ballot files · 38,400 of 154,000"

const meta = {
    title: "Admin/Components/TaskProgressMessage",
    component: TaskProgressMessage,
    args: {
        view: {
            state: ETaskProgressState.RUNNING,
            percentage: 47,
            percentageText: "47%",
            summary: SUMMARY,
        },
    },
} satisfies Meta<typeof TaskProgressMessage>
export default meta
type Story = StoryObj<typeof meta>

export const Running: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText(SUMMARY)).toBeVisible()
        await expect(canvas.getByText("47%")).toBeVisible()
    },
}
