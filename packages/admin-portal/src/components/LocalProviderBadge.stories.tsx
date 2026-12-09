// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {LocalProviderBadge} from "./LocalProviderBadge"

const meta = {
    title: "Admin/Components/LocalProviderBadge",
    component: LocalProviderBadge,
} satisfies Meta<typeof LocalProviderBadge>
export default meta
type Story = StoryObj<typeof meta>

export const MarksTheLocalProvider: Story = {
    args: {id: "local-provider"},
    play: async ({canvasElement}) => {
        const label = within(canvasElement).getByText("Local provider")
        await expect(label).toBeVisible()
        await expect(canvasElement.querySelector("#local-provider")).toContainElement(label)
    },
}
