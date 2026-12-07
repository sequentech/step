// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {EVoterListScope, needsVoterListScope, showVoterList} from "./voterListAccess"

const POSTS = ["BANGKOK", "HONGKONG", "CANBERRA", "MELBOURNE"]

describe("the event's voter list", () => {
    it("shows for a user with no labels, without asking the server", () => {
        expect(needsVoterListScope(true, [])).toBe(false)
        expect(showVoterList(true, [], undefined)).toBe(true)
    })

    it("shows for a user whose labels the server says reach every election", () => {
        expect(needsVoterListScope(true, POSTS)).toBe(true)
        expect(showVoterList(true, POSTS, EVoterListScope.EVENT)).toBe(true)
    })

    it("hides from a user the server limits to some Posts: 1 label, or 3 of 4", () => {
        for (const labels of [POSTS.slice(0, 1), POSTS.slice(0, 3)]) {
            expect(needsVoterListScope(true, labels)).toBe(true)
            expect(showVoterList(true, labels, EVoterListScope.ELECTION)).toBe(false)
        }
    })

    it("hides from a user with labels until the server answers, or when it fails", () => {
        expect(showVoterList(true, POSTS, undefined)).toBe(false)
    })
})

describe("an election's voter list", () => {
    it("shows whatever the labels, without asking the server", () => {
        for (const labels of [[], POSTS.slice(0, 1), POSTS]) {
            expect(needsVoterListScope(false, labels)).toBe(false)
            expect(showVoterList(false, labels, undefined)).toBe(true)
        }
    })
})
