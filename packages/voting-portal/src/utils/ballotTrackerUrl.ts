// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    EPublicBallotLookupPolicy,
    getPublicBallotLookupPolicy,
    IElectionEventPresentation,
} from "@sequentech/ui-core"

export const PUBLIC_BALLOT_LOCATOR_SEGMENT = "public-ballot-locator"

const PUBLIC_BALLOT_LOCATOR_ROUTE = new RegExp(
    `^/tenant/[^/]+/event/[^/]+/election/[^/]+/${PUBLIC_BALLOT_LOCATOR_SEGMENT}/?$`
)

/** Whether the path is the public locator, which needs no login. */
export const isPublicBallotLocatorPath = (pathname: string): boolean =>
    PUBLIC_BALLOT_LOCATOR_ROUTE.test(pathname)

/** The public check needs both the event's consent and a harvest address. */
export const isPublicBallotLookupAvailable = (
    presentation: IElectionEventPresentation | null | undefined,
    harvestUrl: string | undefined
): boolean =>
    getPublicBallotLookupPolicy(presentation) === EPublicBallotLookupPolicy.ENABLED &&
    !!harvestUrl?.trim()

export interface BallotTrackerUrlParams {
    origin: string
    tenantId: string
    eventId: string
    electionId: string
    ballotId: string
    isKiosk: boolean
    presentation: IElectionEventPresentation | null | undefined
    harvestUrl: string | undefined
}

/**
 * The address a voter keeps to look up the ballot later, as a link or a QR
 * code. It is the public locator when the event allows it, with the Ballot ID
 * in the fragment so that it never reaches server logs; otherwise the locator
 * that needs a login.
 */
export const buildBallotTrackerUrl = ({
    origin,
    tenantId,
    eventId,
    electionId,
    ballotId,
    isKiosk,
    presentation,
    harvestUrl,
}: BallotTrackerUrlParams): string => {
    const electionPath = `${origin}/tenant/${tenantId}/event/${eventId}/election/${electionId}`
    if (isPublicBallotLookupAvailable(presentation, harvestUrl)) {
        return `${electionPath}/${PUBLIC_BALLOT_LOCATOR_SEGMENT}#${ballotId.toLowerCase()}`
    }
    return `${electionPath}/ballot-locator/${ballotId}${isKiosk ? "?kiosk" : ""}`
}
