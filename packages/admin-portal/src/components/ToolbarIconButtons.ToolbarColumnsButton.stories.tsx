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
import {ToolbarButtonGroup, ToolbarColumnsButton} from "./ToolbarIconButtons"

const TOOLTIP = "Choose the columns to show"

let boundary: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

const meta = {
    title: "Admin/Components/ToolbarColumnsButton",
    component: ToolbarColumnsButton,
    beforeEach: () => {
        boundary = graphqlBoundary({})
        data = resourceBoundary({sequent_backend_area: areaRecords()})
    },
    render: () => (
        <ToolbarList boundary={boundary} data={data}>
            <ToolbarButtonGroup>
                <ToolbarColumnsButton />
            </ToolbarButtonGroup>
        </ToolbarList>
    ),
} satisfies Meta<typeof ToolbarColumnsButton>
export default meta
type Story = StoryObj<typeof meta>

async function loadedButton(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await canvas.findByText("North district")
    return canvas.getByRole("button", {name: "Columns"})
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

export const HidesAColumn: Story = {
    play: async ({canvasElement}) => {
        const button = await loadedButton(canvasElement)
        // The open menu hides the table from assistive technology, not from the screen.
        const column = () =>
            within(canvasElement).queryByRole("columnheader", {name: "Description", hidden: true})
        expect(column()).toBeVisible()
        await userEvent.click(button)
        await userEvent.click(
            await within(document.body).findByRole("switch", {name: "Description"})
        )
        await waitFor(() => expect(column()).toBeNull())
        await userEvent.keyboard("{Escape}")
        await waitFor(() => expect(within(document.body).queryByRole("switch")).toBeNull())
    },
}
