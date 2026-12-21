/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import "@testing-library/jest-dom"
import {render, screen} from "@testing-library/react"
import {needsTreeLevelAnchor, TreeLevelAnchor} from "./TreeLevelAnchor"

/** How the COMELEC tenant look finds a nested tree level to draw its lines. */
const TENANT_TREE_LEVEL = 'div:has(> div > a[class*="sequent_backend_"])'

describe("needsTreeLevelAnchor (meta#15601)", () => {
    it("marks a nested level whose user may not add to it, as an SBEI member", () => {
        expect(needsTreeLevelAnchor("sequent_backend_election", false)).toBe(true)
        expect(needsTreeLevelAnchor("sequent_backend_contest", false)).toBe(true)
        expect(needsTreeLevelAnchor("sequent_backend_candidate", false)).toBe(true)
    })

    it("leaves a level alone that already has its Add row", () => {
        expect(needsTreeLevelAnchor("sequent_backend_election", true)).toBe(false)
        expect(needsTreeLevelAnchor("sequent_backend_contest", true)).toBe(false)
    })

    it("leaves the top level alone, which adds with a button", () => {
        expect(needsTreeLevelAnchor("sequent_backend_election_event", false)).toBe(false)
        expect(needsTreeLevelAnchor("sequent_backend_election_event", true)).toBe(false)
    })
})

describe("TreeLevelAnchor (meta#15601)", () => {
    const level = (anchor: boolean) =>
        render(
            <div data-testid="level">
                <div className="MuiBox-root">
                    <div>
                        <a href="/sequent_backend_contest/1">PRESIDENT</a>
                    </div>
                </div>
                {anchor && <TreeLevelAnchor resourceName="sequent_backend_contest" />}
            </div>
        )

    it("lets the tenant look find a level without an Add row", () => {
        level(true)
        const matched = document.querySelector(TENANT_TREE_LEVEL)
        expect(matched).toBe(screen.getByTestId("level"))
    })

    it("is what the tenant look finds: without it the level stays flat", () => {
        level(false)
        expect(document.querySelector(TENANT_TREE_LEVEL)).toBeNull()
    })

    it("shows nothing, links nowhere and stays out of the accessibility tree", () => {
        level(true)
        const row = screen.getByTestId("tree-level-anchor")
        expect(row).toHaveStyle({display: "none"})
        expect(row).toHaveAttribute("aria-hidden", "true")
        const anchor = row.querySelector("a")!
        expect(anchor).not.toHaveAttribute("href")
        expect(anchor).toHaveAttribute("tabindex", "-1")
        expect(anchor).toBeEmptyDOMElement()
        expect(screen.getAllByRole("link")).toHaveLength(1)
    })
})
