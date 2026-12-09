// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {useParams} from "react-router-dom"
import {EScreenCapturePolicy, IElectionEventPresentation} from "@sequentech/ui-core"
import {TenantEventType} from "../.."
import {useAppSelector} from "../../store/hooks"
import {selectFirstBallotStyle} from "../../store/ballotStyles/ballotStylesSlice"
import {selectElectionEventById} from "../../store/electionEvents/electionEventsSlice"

/** The event's screen-capture policy, from its published ballot when there is one. */
export const useScreenCapturePolicy = (): EScreenCapturePolicy => {
    const {eventId} = useParams<TenantEventType>()
    const ballotStyle = useAppSelector(selectFirstBallotStyle)
    const electionEvent = useAppSelector(selectElectionEventById(eventId))

    const presentation: IElectionEventPresentation | undefined =
        ballotStyle?.ballot_eml.election_event_presentation ??
        electionEvent?.presentation ??
        undefined
    return presentation?.screen_capture_policy ?? EScreenCapturePolicy.DISABLED
}

/** The voter is told the ballot is secret: the notice, the reminders and the watermark. */
export const warnsAboutCapture = (policy: EScreenCapturePolicy): boolean =>
    policy === EScreenCapturePolicy.WARN || policy === EScreenCapturePolicy.WARN_AND_MASK

/** The ballot is also covered while the window isn't in use, and doesn't print. */
export const masksBallot = (policy: EScreenCapturePolicy): boolean =>
    policy === EScreenCapturePolicy.WARN_AND_MASK
