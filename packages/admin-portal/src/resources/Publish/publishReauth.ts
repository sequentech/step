// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EPublishActions} from "@/types/publishActions"
import {EPublishType} from "./EPublishType"

/** Where a Publish tab is: in an election, or in the whole election event. */
interface IPublishScope {
    electionEventId: string
    electionId?: string
}

/** The address of the Publish tab that is open now, to come back to after signing in again. */
export const getPublishTabUrl = (publishType: EPublishType): string => {
    const url = new URL(window.location.href)
    const tabIndex =
        publishType === EPublishType.Event
            ? (localStorage.getItem("electionEventPublishTabIndex") ?? "8")
            : (localStorage.getItem("electionPublishTabIndex") ?? "4")
    url.searchParams.set("tabIndex", tabIndex)

    return url.toString()
}

/** Remembers which publication was about to be reviewed when signing in again was needed. */
export const storePendingReview = (scope: IPublishScope, ballotPublicationId: string): void => {
    sessionStorage.setItem(
        EPublishActions.PENDING_PUBLISH_REVIEW,
        JSON.stringify({...scope, ballotPublicationId})
    )
}

/**
 * The publication to review again in this Publish tab, if there is one. It is forgotten
 * when read, so that it's reopened once at most.
 */
export const takePendingReview = (scope: IPublishScope): string | undefined => {
    const stored = sessionStorage.getItem(EPublishActions.PENDING_PUBLISH_REVIEW)
    if (!stored) {
        return undefined
    }
    sessionStorage.removeItem(EPublishActions.PENDING_PUBLISH_REVIEW)

    try {
        const review: Partial<IPublishScope & {ballotPublicationId: string}> | null =
            JSON.parse(stored)

        return review?.electionEventId === scope.electionEventId &&
            review.electionId === scope.electionId
            ? review.ballotPublicationId
            : undefined
    } catch {
        return undefined
    }
}
