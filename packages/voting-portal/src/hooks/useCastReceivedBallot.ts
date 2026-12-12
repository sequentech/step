// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useApolloClient, useMutation} from "@apollo/client/react"
import {useTranslation} from "react-i18next"
import {useStore} from "react-redux"
import type {RootState} from "../store/store"
import {IBallotBoxKey, ICastReceipt, escapeTranslationValues} from "@sequentech/ui-core"
import type {IReceivedBallotV3} from "../store/receivedBallots/receivedBallotsSlice"
import {CastBallotMutation} from "../gql/graphql"
import {CAST_BALLOT} from "../queries/CastBallot"
import {provideBallotService} from "../services/BallotService"
import {castVoteErrorMessage} from "../services/CastVoteErrors"
import {CastBallotsErrorType} from "../services/VotingPortalError"
import {addCastVotes} from "../store/castVotes/castVotesSlice"
import {useAppDispatch} from "../store/hooks"
import {clearAuditableBallot} from "../store/auditableBallots/auditableBallotsSlice"
import {setConfirmationScreenData} from "../store/castVotes/confirmationScreenDataSlice"
import {clearBallotSent} from "../store/receivedBallots/sentBallotMarker"
import {EStageCheck, runCastReceipt} from "../services/vitrine/castReceipt"
import type {ITransparency} from "../services/vitrine/presentation"
import {
    receivedShortLen,
    receivedTrackingDigest,
    receivedTrackingIdOf,
} from "../services/vitrine/trackingId"
import {ETransparencyMode, IVitrineCast} from "../services/vitrine/types"
import {voterContextFor} from "../services/vitrine/voterContext"
import {voterForward} from "../services/vitrine/forward"

/** What the voter reads as the ballot's ID: its Tracking ID (v3 once this
 * device checked it), else none. Never the ballot box's receipt key
 * (`ballot_id`), which is not a code the log or the tracker know. */
export const receivedBallotTrackingId = (receivedBallot: IReceivedBallotV3): string | undefined =>
    receivedTrackingIdOf(receivedBallot)

/** The confirmation's code for a received ballot: the same code review
 * showed, or the same "no code" state. */
export const receivedConfirmationCode = (
    receivedBallot: IReceivedBallotV3
): {ballotId: string; shortLen: 8 | 12; noCode?: true} => {
    const id = receivedBallotTrackingId(receivedBallot)
    return {
        ballotId: id ?? "",
        shortLen: receivedShortLen(receivedBallot),
        ...(id ? {} : {noCode: true as const}),
    }
}

/** What the cast came to. The vitrine answer is data for the confirmation. */
export type TReceivedCastResult = {ok: false} | {ok: true; vitrine: IVitrineCast | null}

// A ballot the ballot box received at review, with the voter's signed request
// to cast it. It holds no key, so it can wait in the session for a fresh
// sign-in.
export interface IReceivedCast {
    receivedBallot: IReceivedBallotV3
    ballotBoxKey: IBallotBoxKey
    castSignature: string
}

// Signs "cast this Ballot ID" with the key that signed the ballot at review.
// Throws when the page no longer holds that key.
export const signReceivedCast = (
    receivedBallot: IReceivedBallotV3,
    ballotBoxKey: IBallotBoxKey
): IReceivedCast => ({
    receivedBallot,
    ballotBoxKey,
    castSignature: provideBallotService().signBallotCast(
        receivedBallot.election_id,
        receivedBallot.voter_signing_pk,
        receivedBallot.ballot_id
    ),
})

/**
 * Casts a received ballot. The cast counts as done only once this device has
 * checked the ballot box's signature over the cast receipt.
 */
export const useCastReceivedBallot = () => {
    const {t} = useTranslation()
    const dispatch = useAppDispatch()
    const store = useStore<RootState>()
    const client = useApolloClient()
    const [castBallot] = useMutation<CastBallotMutation>(CAST_BALLOT)
    const {verifyCastReceipt, forgetVoterSigningKey} = provideBallotService()

    return async (
        {receivedBallot, ballotBoxKey, castSignature}: IReceivedCast,
        reportError: (msg: string) => void,
        isCurrent: () => boolean = () => true,
        transparency?: ITransparency
    ): Promise<TReceivedCastResult> => {
        const setErrorMsg = (message: string) => {
            if (isCurrent()) reportError(message)
        }
        let answer: NonNullable<CastBallotMutation["cast_ballot"]>
        try {
            const result = await castBallot({
                variables: {
                    electionId: receivedBallot.election_id,
                    ballotId: receivedBallot.ballot_id,
                    castSignature,
                },
            })
            const cast = result.data?.cast_ballot
            if (result.error || !cast) {
                console.log(result.error?.message)
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.UNABLE_TO_FETCH_DATA}`))
                return {ok: false}
            }
            answer = cast
        } catch (error) {
            console.log(error)
            setErrorMsg(castVoteErrorMessage(error, t))
            return {ok: false}
        }

        // The signature must cover the ballot this device asked to cast, so
        // only the time, the key and the signature are taken from the answer.
        const castReceipt: ICastReceipt = {
            election_event_id: receivedBallot.election_event_id,
            election_id: receivedBallot.election_id,
            ballot_id: receivedBallot.ballot_id,
            received_at: receivedBallot.received_at,
            cast_at: answer.cast_at,
            key_id: answer.key_id,
            cast_signature: castSignature,
            cast_receipt_signature: answer.cast_receipt_signature,
        }
        try {
            verifyCastReceipt(ballotBoxKey, castReceipt)
        } catch (error) {
            console.error("The ballot box's cast receipt does not verify:", error)
            setErrorMsg(
                t(
                    `reviewScreen.error.${CastBallotsErrorType.INCONSISTENT_HASH}`,
                    escapeTranslationValues({
                        ballotId: receivedBallot.ballot_id,
                        auditableBallotHash: receivedBallot.ballot_hash,
                    })
                )
            )
            return {ok: false}
        }

        // With transparency on, the cast counts as done when the log's receipt
        // (or an acceptable promise) for the `cast` entry checks. A queued entry
        // leaves the ballot box's own signature, checked above, to the
        // confirmation screen, which keeps asking the log.
        const vitrine: IVitrineCast | null = answer.vitrine ?? null
        // A ballot whose Tracking ID answer didn't check has no ID this device
        // vouches for: it is cast all the same, unchecked (extra checks never
        // block a vote).
        const checkLog =
            transparency &&
            transparency.mode !== ETransparencyMode.DISABLED &&
            !receivedBallot.trackingProblem
        if (transparency && checkLog) {
            const digest = await receivedTrackingDigest(receivedBallot)
            const controller = new AbortController()
            const eventId = receivedBallot.election_event_id
            const electionId = receivedBallot.election_id
            const check = digest
                ? await new Promise<EStageCheck>((resolve) => {
                      void runCastReceipt({
                          cast: vitrine,
                          target: {eventId, electionId, stage: "cast", ballotId: digest},
                          transparency,
                          context: () => voterContextFor(client, eventId, electionId),
                          forward: voterForward(client, eventId),
                          signal: controller.signal,
                          checkOnly: true,
                          onChecked: resolve,
                          onView: () => undefined,
                      }).then(() => resolve(EStageCheck.FAILED))
                  })
                : EStageCheck.FAILED
            // The confirmation screen checks and upgrades again from the answer.
            controller.abort()
            if (check === EStageCheck.FAILED) {
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.NOT_RECEIVED}`))
                return {ok: false}
            }
        }

        if (!isCurrent()) return {ok: false}

        const currentBallot =
            store.getState().auditableBallots[receivedBallot.election_id]?.auditableBallot
        if (!currentBallot || currentBallot.ballot_hash === receivedBallot.ballot_hash) {
            forgetVoterSigningKey(receivedBallot.election_id)
            dispatch(clearAuditableBallot(receivedBallot.election_id))
        }
        clearBallotSent(receivedBallot.election_id)
        dispatch(
            setConfirmationScreenData({
                electionId: receivedBallot.election_id,
                confirmationScreenData: {
                    ...receivedConfirmationCode(receivedBallot),
                    isDemo: false,
                    ...(transparency && checkLog ? {vitrine: {cast: vitrine, transparency}} : {}),
                },
            })
        )
        dispatch(
            addCastVotes([
                {
                    id: answer.cast_vote_id,
                    tenant_id: receivedBallot.tenant_id,
                    election_id: receivedBallot.election_id,
                    election_event_id: receivedBallot.election_event_id,
                    created_at: answer.cast_at,
                },
            ])
        )
        return {ok: true, vitrine}
    }
}
