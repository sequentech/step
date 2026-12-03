// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {designReviewState, isDesignPublishedOnly} from "./designReviewState"
import type {IDesignReview} from "@/queries/CheckBallotPublicationDesign"

const signed = (approved: boolean, mismatches: string[] = []) => ({
    external_id: "ov-2028",
    revision: 3,
    manifest_sha256: "ab".repeat(32),
    approved,
    mismatches,
})

const review = (overrides: Partial<IDesignReview>): IDesignReview => ({
    ballot_publication_id: "publication",
    published: false,
    official_keys: false,
    signed: signed(true),
    ...overrides,
})

describe("designReviewState", () => {
    it("shows an approved draft before keys as design review only", () => {
        expect(designReviewState(review({}))).toEqual({
            design: "approved",
            notForVoting: true,
            keysPending: true,
            mismatches: [],
        })
    })

    it("names every mismatch of a design that is not approved", () => {
        const state = designReviewState(
            review({signed: signed(false, ["the ballot of North in officers is not ..."])})
        )
        expect(state.design).toBe("not-approved")
        expect(state.mismatches).toEqual(["the ballot of North in officers is not ..."])
    })

    it("says when the event has no signed configuration to compare with", () => {
        expect(designReviewState(review({signed: null})).design).toBe("unsigned")
    })

    it("never shows an unpublished draft as for voting, even with official keys", () => {
        const state = designReviewState(review({official_keys: true}))
        expect(state.keysPending).toBe(false)
        expect(state.notForVoting).toBe(true)
    })

    it("keeps a publication without official keys out of voting", () => {
        expect(designReviewState(review({published: true})).notForVoting).toBe(true)
        expect(designReviewState(review({published: true, official_keys: true})).notForVoting).toBe(
            false
        )
    })
})

describe("isDesignPublishedOnly", () => {
    it("marks a design publication until a normal Publish supersedes it", () => {
        expect(isDesignPublishedOnly({design_published_at: "2026-12-01T10:00:00Z"})).toBe(true)
        expect(
            isDesignPublishedOnly({
                design_published_at: "2026-12-01T10:00:00Z",
                published_at: "2026-12-02T10:00:00Z",
            })
        ).toBe(false)
        expect(isDesignPublishedOnly({published_at: "2026-12-02T10:00:00Z"})).toBe(false)
        expect(isDesignPublishedOnly({})).toBe(false)
    })
})
