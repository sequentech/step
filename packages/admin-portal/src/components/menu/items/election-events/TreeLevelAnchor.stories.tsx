// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {TREE_RESOURCE_NAMES} from "../ElectionEvents"
import {TreeLevelAnchor} from "./TreeLevelAnchor"

/** How the COMELEC tenant look finds a nested tree level to draw its lines. */
const TENANT_TREE_LEVEL = 'div:has(> div > a[class*="sequent_backend_"])'

/**
 * A nested level of the election-event tree whose user may not add to it, such
 * as an SBEI member's contests: one item and, in place of the "Add …" row, the
 * hidden anchor.
 */
const meta = {
    title: "Admin/Menu/Items/Election events/TreeLevelAnchor",
    component: TreeLevelAnchor,
    args: {resourceName: "sequent_backend_contest"},
    argTypes: {
        resourceName: {
            control: "select",
            options: TREE_RESOURCE_NAMES.filter(
                (name) => name !== "sequent_backend_election_event"
            ),
        },
    },
    render: (args) => (
        <div data-testid="level">
            <div>
                <div>
                    <a href="#president">PRESIDENT</a>
                </div>
            </div>
            <TreeLevelAnchor {...args} />
        </div>
    ),
} satisfies Meta<typeof TreeLevelAnchor>
export default meta
type Story = StoryObj<typeof meta>

export const ContestLevel: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        // The tenant look finds the level by the anchor, so it draws its lines.
        expect(canvasElement.querySelector(TENANT_TREE_LEVEL)).toBe(canvas.getByTestId("level"))
        const row = canvas.getByTestId("tree-level-anchor")
        const anchor = row.querySelector("a")
        expect(anchor).toHaveClass(args.resourceName)
        // It shows nothing, links nowhere and stays out of the accessibility tree.
        expect(row).not.toBeVisible()
        expect(row).toHaveAttribute("aria-hidden", "true")
        expect(anchor).not.toHaveAttribute("href")
        expect(anchor).toBeEmptyDOMElement()
        expect(canvas.getAllByRole("link")).toEqual([canvas.getByRole("link", {name: "PRESIDENT"})])
        // Keyboard users pass from the item straight out of the level.
        await userEvent.tab()
        expect(canvas.getByRole("link", {name: "PRESIDENT"})).toHaveFocus()
        await userEvent.tab()
        expect(anchor).not.toHaveFocus()
    },
}

export const CandidateLevel: Story = {
    args: {resourceName: "sequent_backend_candidate"},
    play: ContestLevel.play,
}
