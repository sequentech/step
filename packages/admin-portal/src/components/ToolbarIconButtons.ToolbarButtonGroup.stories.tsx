// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import PauseCircleIcon from "@mui/icons-material/PauseCircle"
import PlayCircleIcon from "@mui/icons-material/PlayCircle"
import StopCircleIcon from "@mui/icons-material/StopCircle"
import {i18n} from "@sequentech/ui-core"
import {ToolbarButtonGroup, ToolbarIconButton} from "./ToolbarIconButtons"

const noAction = () => undefined

const meta = {
    title: "Admin/Components/ToolbarButtonGroup",
    component: ToolbarButtonGroup,
    args: {
        children: [
            <ToolbarIconButton
                key="start"
                label="Start Voting"
                icon={<PlayCircleIcon />}
                onClick={noAction}
            />,
            <ToolbarIconButton
                key="pause"
                label="Pause Voting"
                icon={<PauseCircleIcon />}
                onClick={noAction}
                disabled
            />,
            <ToolbarIconButton
                key="stop"
                label="Stop Voting"
                icon={<StopCircleIcon />}
                onClick={noAction}
            />,
        ],
    },
    argTypes: {children: {table: {disable: true}}},
    parameters: {layout: "padded"},
} satisfies Meta<typeof ToolbarButtonGroup>
export default meta
type Story = StoryObj<typeof meta>

function expectOneJoinedRow(canvasElement: HTMLElement) {
    const group = within(canvasElement).getByRole("group", {
        name: i18n.t("common.label.actions"),
    })
    const rects = within(group)
        .getAllByRole("button")
        .map((button) => button.getBoundingClientRect())
    expect(rects).toHaveLength(3)
    rects.forEach((rect, index) => {
        expect(rect.top).toBe(rects[0].top)
        if (index) expect(rect.left).toBeCloseTo(rects[index - 1].right, 0)
    })
    return {group: group.getBoundingClientRect(), last: rects[rects.length - 1]}
}

export const JoinedAndRightAligned: Story = {
    play: async ({canvasElement}) => {
        const {group, last} = expectOneJoinedRow(canvasElement)
        expect(last.right).toBeCloseTo(group.right, 0)
    },
}

/** Even without room for its buttons, it keeps them in one row. */
export const NeverWraps: Story = {
    decorators: [
        (Story) => (
            <div style={{width: 100, marginLeft: 100}}>
                <Story />
            </div>
        ),
    ],
    play: async ({canvasElement}) => {
        expectOneJoinedRow(canvasElement)
    },
}
