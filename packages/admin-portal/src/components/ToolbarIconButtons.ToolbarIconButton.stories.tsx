// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, within} from "storybook/test"
import StopCircleIcon from "@mui/icons-material/StopCircle"
import {focusTooltip, hoverTooltip} from "./__stories__/ToolbarFixture"
import {ToolbarButtonGroup, ToolbarIconButton} from "./ToolbarIconButtons"

const LABEL = "Stop Voting"
const REASON = "Voting has not started."

const meta = {
    title: "Admin/Components/ToolbarIconButton",
    component: ToolbarIconButton,
    args: {label: LABEL, icon: <StopCircleIcon />, onClick: fn()},
    argTypes: {icon: {table: {disable: true}}, onClick: {table: {disable: true}}},
    parameters: {layout: "padded"},
    render: (args) => (
        <ToolbarButtonGroup>
            <ToolbarIconButton {...args} />
        </ToolbarButtonGroup>
    ),
} satisfies Meta<typeof ToolbarIconButton>
export default meta
type Story = StoryObj<typeof meta>

const button = (canvasElement: HTMLElement) =>
    within(canvasElement).getByRole("button", {name: LABEL})

export const Enabled: Story = {
    play: async ({canvasElement, args}) => {
        await userEvent.click(button(canvasElement))
        expect(args.onClick).toHaveBeenCalledTimes(1)
        // It opens no menu, so it announces none.
        expect(button(canvasElement)).not.toHaveAttribute("aria-haspopup")
    },
}

export const Disabled: Story = {
    args: {disabled: true},
    parameters: {widgets: ["ToolbarTooltip"]},
    play: async ({canvasElement}) => {
        expect(button(canvasElement)).toBeDisabled()
        expect(await hoverTooltip(button(canvasElement))).toBe(LABEL)
    },
}

/** The tooltip adds why; the name stays the action alone. */
export const DisabledWithAReason: Story = {
    args: {disabled: true, disabledReason: REASON},
    parameters: {widgets: ["ToolbarTooltip"]},
    play: async ({canvasElement}) => {
        expect(button(canvasElement)).toBeDisabled()
        expect(await hoverTooltip(button(canvasElement))).toBe(`${LABEL}${REASON}`)
    },
}

/** A reason that no longer applies is not shown. */
export const TooltipOnHover: Story = {
    args: {disabledReason: REASON},
    parameters: {widgets: ["ToolbarTooltip"]},
    play: async ({canvasElement}) => {
        expect(await hoverTooltip(button(canvasElement))).toBe(LABEL)
    },
}

export const TooltipOnKeyboardFocus: Story = {
    parameters: {widgets: ["ToolbarTooltip"]},
    play: async ({canvasElement, args}) => {
        expect(await focusTooltip(button(canvasElement))).toBe(LABEL)
        await userEvent.keyboard("{Enter}")
        expect(args.onClick).toHaveBeenCalledTimes(1)
    },
}

export const MenuOpen: Story = {
    args: {menuOpen: true},
    play: async ({canvasElement}) => {
        expect(button(canvasElement)).toHaveAttribute("aria-haspopup", "menu")
        expect(button(canvasElement)).toHaveAttribute("aria-expanded", "true")
    },
}
