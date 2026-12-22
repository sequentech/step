// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    EPublicBallotLookupPolicy,
    getPublicBallotLookupPolicy,
    IElectionEventPresentation,
} from "@sequentech/ui-core"
import {getKioskAwareUrl} from "./kioskUrls"

export const PUBLIC_BALLOT_LOCATOR_SEGMENT = "public-ballot-locator"

const PUBLIC_BALLOT_LOCATOR_ROUTE = new RegExp(
    `^/tenant/[^/]+/event/[^/]+/election/[^/]+/${PUBLIC_BALLOT_LOCATOR_SEGMENT}/?$`
)

/** Whether the path is the public locator, which needs no login. */
export const isPublicBallotLocatorPath = (pathname: string): boolean =>
    PUBLIC_BALLOT_LOCATOR_ROUTE.test(pathname)

/** The public check is offered when the election event allows it. */
export const isPublicBallotLookupAvailable = (
    presentation: IElectionEventPresentation | null | undefined
): boolean => getPublicBallotLookupPolicy(presentation) === EPublicBallotLookupPolicy.ENABLED

export interface BallotTrackerUrlParams {
    origin: string
    tenantId: string
    eventId: string
    electionId: string
    ballotId: string
    isKiosk: boolean
    /** The voting portal that any device can open, when it has another origin. */
    votingPortalUrl?: string
    presentation: IElectionEventPresentation | null | undefined
}

/**
 * The address a voter keeps to look up the ballot later, as a link or a QR
 * code. It is the public locator when the event allows it, with the Ballot ID
 * in the fragment so that it never reaches server logs; otherwise the locator
 * that needs a login.
 *
 * Voters open the public locator on their own devices, which a kiosk's address
 * may refuse, so a kiosk links to the regular portal's when it is configured.
 */
export const buildBallotTrackerUrl = ({
    origin,
    tenantId,
    eventId,
    electionId,
    ballotId,
    isKiosk,
    votingPortalUrl,
    presentation,
}: BallotTrackerUrlParams): string => {
    const electionPath = `/tenant/${tenantId}/event/${eventId}/election/${electionId}`
    if (isPublicBallotLookupAvailable(presentation)) {
        const portal = getKioskAwareUrl(origin, votingPortalUrl, isKiosk).replace(/\/+$/, "")
        return `${portal}${electionPath}/${PUBLIC_BALLOT_LOCATOR_SEGMENT}#${ballotId.toLowerCase()}`
    }
    return `${origin}${electionPath}/ballot-locator/${ballotId}${isKiosk ? "?kiosk" : ""}`
}
