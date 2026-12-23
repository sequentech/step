// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useEffect, useRef, useState} from "react"
import {useMutation} from "@apollo/client/react"
import {useTranslation} from "react-i18next"
import {
    EVoterSigningPolicy,
    IAuditableBallot,
    IAuditableMultiBallot,
    IAuditableSingleBallot,
    IVoterCredential,
} from "@sequentech/ui-core"
import {IssueVoterCredentialMutation} from "../gql/graphql"
import {ISSUE_VOTER_CREDENTIAL} from "../queries/IssueVoterCredential"
import {provideBallotService} from "../services/BallotService"
import {browserVoterKey, signWithBrowserVoterKey} from "../services/BrowserVoterKey"
import {castVoteErrorMessage} from "../services/CastVoteErrors"
import {CastBallotsErrorType} from "../services/VotingPortalError"
import {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {setBallotVoterSignature} from "../store/auditableBallots/auditableBallotsSlice"
import {useAppDispatch} from "../store/hooks"

export enum EVoterCredentialStatus {
    NOT_REQUIRED = "not-required",
    PENDING = "pending",
    SIGNED = "signed",
    FAILED = "failed",
}

export interface IVoterCredentialState {
    status: EVoterCredentialStatus
    errorMsg?: string
}

interface IVoterCredentialParams {
    ballotStyle?: IBallotStyle
    auditableBallot?: IAuditableBallot
    ballotHash?: string
    isMultiContest: boolean
    // Nothing reaches the ballot box: a demo ballot, or no ballot at all.
    skip: boolean
}

export const requiresVoterCredential = (ballotStyle?: IBallotStyle): boolean =>
    ballotStyle?.ballot_eml.election_event_presentation?.voter_signing_policy ===
    EVoterSigningPolicy.WITH_CREDENTIAL

const isSigned = (auditableBallot?: IAuditableBallot): boolean =>
    !!auditableBallot?.voter_signing_pk &&
    !!auditableBallot.voter_ballot_signature &&
    !!auditableBallot.voter_credential

/**
 * In events whose voter signing policy is with-credential, signs the ballot
 * under review with the key the browser keeps, and adds the platform's
 * credential for that key. The ballot box takes the ballot only with both,
 * and an audited ballot shows both.
 */
export const useVoterCredential = ({
    ballotStyle,
    auditableBallot,
    ballotHash,
    isMultiContest,
    skip,
}: IVoterCredentialParams): IVoterCredentialState => {
    const {t} = useTranslation()
    const dispatch = useAppDispatch()
    const [issueVoterCredential] = useMutation<IssueVoterCredentialMutation>(ISSUE_VOTER_CREDENTIAL)
    const {ballotVoterSigningBytes, multiBallotVoterSigningBytes, verifyVoterCredential} =
        provideBallotService()
    const required = requiresVoterCredential(ballotStyle) && !skip
    const signed = isSigned(auditableBallot)
    const [failure, setFailure] = useState<{ballotHash: string; errorMsg: string}>()
    // Each ballot is signed once: going back to the ballot makes a new one.
    const signedBallotHash = useRef<string | undefined>(undefined)

    useEffect(() => {
        if (
            !required ||
            !ballotStyle ||
            !auditableBallot ||
            !ballotHash ||
            signed ||
            signedBallotHash.current === ballotHash
        ) {
            return
        }
        signedBallotHash.current = ballotHash
        const electionId = ballotStyle.election_id
        const fail = (errorMsg: string) => setFailure({ballotHash, errorMsg})

        const sign = async () => {
            let voterSigningPk: string
            let voterBallotSignature: string
            try {
                voterSigningPk = await browserVoterKey(electionId)
                const bytes = isMultiContest
                    ? multiBallotVoterSigningBytes(
                          ballotHash,
                          electionId,
                          auditableBallot as IAuditableMultiBallot
                      )
                    : ballotVoterSigningBytes(
                          ballotHash,
                          electionId,
                          auditableBallot as IAuditableSingleBallot
                      )
                voterBallotSignature = await signWithBrowserVoterKey(
                    electionId,
                    voterSigningPk,
                    bytes
                )
            } catch (error) {
                console.error("The ballot could not be signed:", error)
                fail(t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}`))
                return
            }

            let voterCredential: IVoterCredential
            try {
                const result = await issueVoterCredential({
                    variables: {electionId, voterSigningPk},
                })
                const issued: IVoterCredential | undefined =
                    result.data?.issue_voter_credential?.voter_credential
                if (result.error || !issued) {
                    console.log(result.error?.message)
                    fail(t(`reviewScreen.error.${CastBallotsErrorType.UNABLE_TO_FETCH_DATA}`))
                    return
                }
                voterCredential = issued
            } catch (error) {
                console.log(error)
                fail(castVoteErrorMessage(error, t))
                return
            }

            // The credential must be one the ballot box takes: by the issuer
            // the ballot style publishes, for this event and this key.
            try {
                const issuer = ballotStyle.ballot_eml.voter_credential_issuer
                if (!issuer) {
                    throw new Error("The ballot style publishes no voter credential issuer")
                }
                verifyVoterCredential(
                    voterCredential,
                    issuer,
                    ballotStyle.tenant_id,
                    ballotStyle.election_event_id,
                    voterSigningPk
                )
            } catch (error) {
                console.error("The voter credential does not verify:", error)
                fail(t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}`))
                return
            }
            dispatch(
                setBallotVoterSignature({
                    electionId,
                    ballotHash,
                    voterSigningPk,
                    voterBallotSignature,
                    voterCredential,
                })
            )
        }
        void sign()
    }, [required, ballotStyle, auditableBallot, ballotHash, signed, isMultiContest])

    if (!required) {
        return {status: EVoterCredentialStatus.NOT_REQUIRED}
    }
    if (signed) {
        return {status: EVoterCredentialStatus.SIGNED}
    }
    if (failure && failure.ballotHash === ballotHash) {
        return {status: EVoterCredentialStatus.FAILED, errorMsg: failure.errorMsg}
    }
    return {status: EVoterCredentialStatus.PENDING}
}
