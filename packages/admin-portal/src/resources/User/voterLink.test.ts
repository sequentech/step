// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    VOTERS_TAB_ID,
    linkedVoterFilters,
    voterInLink,
    voterLinkSearch,
    voterLinkTarget,
} from "./voterLink"

describe("a link to a voter", () => {
    it("opens the Voters tab on the voter it names", () => {
        const search = voterLinkSearch("ov-madrid 0042&x")
        const params = new URLSearchParams(search)
        expect(search.startsWith("?")).toBe(true)
        expect(params.get("tabId")).toBe(VOTERS_TAB_ID)
        expect(voterInLink(search)).toBe("ov-madrid 0042&x")
    })

    it("opens the event page, also from an election's page", () => {
        expect(voterLinkTarget("event-1", "ov-madrid-0042")).toEqual({
            pathname: "/sequent_backend_election_event/event-1",
            search: voterLinkSearch("ov-madrid-0042"),
        })
    })

    it("names no voter without one, or with a blank one", () => {
        expect(voterInLink("")).toBeNull()
        expect(voterInLink("?tabId=voters")).toBeNull()
        expect(voterInLink("?tabId=voters&voter=%20")).toBeNull()
    })

    it("filters the list by the Username filter, shown so it can be cleared", () => {
        expect(linkedVoterFilters("ov-madrid-0042")).toEqual({
            filter: {username: {IsLike: "ov-madrid-0042"}},
            displayedFilters: {"username.IsLike": true},
        })
    })
})
