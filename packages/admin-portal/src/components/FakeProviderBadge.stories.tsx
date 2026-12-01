// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {FakeProviderBadge} from "./FakeProviderBadge"

const meta = {
    title: "Admin/Components/FakeProviderBadge",
    component: FakeProviderBadge,
} satisfies Meta<typeof FakeProviderBadge>
export default meta
type Story = StoryObj<typeof meta>

export const MarksTheFakeProvider: Story = {
    args: {id: "fake-provider"},
    play: async ({canvasElement}) => {
        const label = within(canvasElement).getByText("Local provider")
        await expect(label).toBeVisible()
        await expect(canvasElement.querySelector("#fake-provider")).toContainElement(label)
    },
}
