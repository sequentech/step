// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {IDesignReview} from "@/queries/CheckBallotPublicationDesign"

export type DesignVerdict = "approved" | "not-approved" | "unsigned"

export interface DesignReviewState {
    /** Whether the ballots are the signed configuration's approved designs. */
    design: DesignVerdict
    /**
     * Whether the draft is for design review only: true until it is published
     * with official election keys. A draft is never for voting; Publish makes
     * it usable, and Publish still requires verified keys.
     */
    notForVoting: boolean
    /** Whether official election keys are still missing. */
    keysPending: boolean
    mismatches: string[]
}

/**
 * Whether a publication in the history shows as design published: recorded
 * as the signed design and not (yet) published, so never for voting. A
 * normal Publish with verified keys supersedes it.
 */
export const isDesignPublishedOnly = (record: {
    design_published_at?: string | null
    published_at?: string | null
}): boolean => Boolean(record.design_published_at) && !record.published_at

export function designReviewState(review: IDesignReview): DesignReviewState {
    const design: DesignVerdict = !review.signed
        ? "unsigned"
        : review.signed.approved
          ? "approved"
          : "not-approved"
    const keysPending = !review.official_keys
    return {
        design,
        notForVoting: !review.published || keysPending,
        keysPending,
        mismatches: review.signed?.approved ? [] : (review.signed?.mismatches ?? []),
    }
}
