// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useCallback, useRef} from "react"
import {
    BallotSelection,
    EVoterSigningPolicy,
    IAuditableMultiBallot,
    IAuditableSingleBallot,
    isUndefined,
} from "@sequentech/ui-core"
import {provideBallotService} from "../services/BallotService"
import {isReceivedAtReview} from "./useReceiveBallot"
import {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {setBallotSelection} from "../store/ballotSelections/ballotSelectionsSlice"
import {setAuditableBallot} from "../store/auditableBallots/auditableBallotsSlice"
import {useAppDispatch} from "../store/hooks"
import {EEncryptOutcome} from "../services/EncryptOutcome"
import {useBoothCheck} from "./useBoothCheck"
import {newAuditSeed} from "../services/auditSeed"

export const useEncryptBallotForReview = () => {
    const dispatch = useAppDispatch()
    const {checkBeforeEncrypting, boothRefusal, dismissBoothRefusal} = useBoothCheck()
    const running = useRef(false)
    const {
        encryptBallotSelection,
        encryptMultiBallotSelection,
        decodeAuditableBallot,
        decodeAuditableMultiBallot,
        signHashableMultiBallot,
        signHashableBallot,
        hashMultiBallot,
        hashBallot,
    } = provideBallotService()

    const encryptNow = useCallback(
        (
            ballotStyle: IBallotStyle,
            selectionState: BallotSelection,
            isMultiContest: boolean
        ): boolean => {
            try {
                // The ballot box receives only ballots their voter has signed.
                const doSignBallot =
                    ballotStyle.ballot_eml.election_event_presentation?.voter_signing_policy ===
                        EVoterSigningPolicy.WITH_SIGNATURE || isReceivedAtReview(ballotStyle)

                // One seed per ballot derives every ciphertext's randomness, so
                // that it opens the ballot on a second device after an audit.
                const auditSeed = newAuditSeed()
                const auditableBallot = isMultiContest
                    ? encryptMultiBallotSelection(selectionState, ballotStyle.ballot_eml, auditSeed)
                    : encryptBallotSelection(selectionState, ballotStyle.ballot_eml, auditSeed)

                const ballotId = isMultiContest
                    ? hashMultiBallot(auditableBallot as IAuditableMultiBallot)
                    : hashBallot(auditableBallot as IAuditableSingleBallot)

                if (doSignBallot) {
                    const signedContent = isMultiContest
                        ? signHashableMultiBallot(
                              ballotId,
                              ballotStyle.election_id,
                              auditableBallot as IAuditableMultiBallot
                          )
                        : signHashableBallot(
                              ballotId,
                              ballotStyle.election_id,
                              auditableBallot as IAuditableSingleBallot
                          )
                    auditableBallot.voter_signing_pk = signedContent?.public_key
                    auditableBallot.voter_ballot_signature = signedContent?.signature
                }

                let decodedSelectionState = isMultiContest
                    ? decodeAuditableMultiBallot(auditableBallot as IAuditableMultiBallot)
                    : decodeAuditableBallot(auditableBallot as IAuditableSingleBallot)

                const isBlankBallot = Boolean(
                    decodedSelectionState?.length &&
                    decodedSelectionState.every((contest) => contest.is_blank_ballot)
                )

                dispatch(
                    setAuditableBallot({
                        electionId: ballotStyle.election_id,
                        auditableBallot,
                        isBlankBallot,
                        auditSeed,
                    })
                )

                if (!isUndefined(decodedSelectionState) && decodedSelectionState !== null) {
                    dispatch(
                        setBallotSelection({
                            ballotStyle,
                            ballotSelection: decodedSelectionState,
                        })
                    )
                }

                return true
            } catch (error) {
                console.error("Failed to encrypt ballot for review:", error)
                return false
            }
        },
        [
            dispatch,
            encryptBallotSelection,
            encryptMultiBallotSelection,
            decodeAuditableBallot,
            decodeAuditableMultiBallot,
            signHashableMultiBallot,
            signHashableBallot,
            hashMultiBallot,
            hashBallot,
        ]
    )

    const encryptAndStoreBallot = useCallback(
        async (
            ballotStyle: IBallotStyle,
            selectionState: BallotSelection,
            isMultiContest: boolean
        ): Promise<EEncryptOutcome> => {
            if (running.current) {
                return EEncryptOutcome.BUSY
            }
            running.current = true
            try {
                if (!(await checkBeforeEncrypting(ballotStyle))) {
                    return EEncryptOutcome.REFUSED
                }
                return encryptNow(ballotStyle, selectionState, isMultiContest)
                    ? EEncryptOutcome.ENCRYPTED
                    : EEncryptOutcome.FAILED
            } finally {
                running.current = false
            }
        },
        [checkBeforeEncrypting, encryptNow]
    )

    // `encryptNow` skips the booth check, which the Election Architect's preview
    // has no configuration to run against and cannot wait for.
    return {encryptAndStoreBallot, encryptNow, boothRefusal, dismissBoothRefusal}
}
