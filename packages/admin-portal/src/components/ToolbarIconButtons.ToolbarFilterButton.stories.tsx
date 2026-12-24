// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import {areaRecords} from "@/__stories__/fixtures"
import {ToolbarList, focusTooltip, hoverTooltip} from "./__stories__/ToolbarFixture"
import {ToolbarButtonGroup, ToolbarFilterButton} from "./ToolbarIconButtons"

const TOOLTIP = "Add filter"

let boundary: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

const meta = {
    title: "Admin/Components/ToolbarFilterButton",
    component: ToolbarFilterButton,
    beforeEach: () => {
        boundary = graphqlBoundary({})
        data = resourceBoundary({sequent_backend_area: areaRecords()})
    },
    render: () => (
        <ToolbarList boundary={boundary} data={data}>
            <ToolbarButtonGroup>
                <ToolbarFilterButton />
            </ToolbarButtonGroup>
        </ToolbarList>
    ),
} satisfies Meta<typeof ToolbarFilterButton>
export default meta
type Story = StoryObj<typeof meta>

async function loadedButton(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await canvas.findByText("North district")
    return canvas.getByRole("button", {name: "Add filter"})
}

export const TooltipOnHover: Story = {
    play: async ({canvasElement}) => {
        expect(await hoverTooltip(await loadedButton(canvasElement))).toBe(TOOLTIP)
    },
}

export const TooltipOnKeyboardFocus: Story = {
    play: async ({canvasElement}) => {
        expect(await focusTooltip(await loadedButton(canvasElement))).toBe(TOOLTIP)
    },
}

export const AddsAFilter: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await loadedButton(canvasElement))
        await userEvent.click(
            await within(document.body).findByRole("menuitemcheckbox", {name: "Name"})
        )
        await userEvent.type(await canvas.findByRole("textbox", {name: "Name"}), "North")
        await waitFor(() => expect(canvas.queryByText("South district")).toBeNull())
        expect(canvas.getByText("North district")).toBeVisible()
    },
}
