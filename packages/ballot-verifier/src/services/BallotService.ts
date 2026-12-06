// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    hashMultiBallot,
    hashBallot512,
    decodeAuditableBallot,
    decodeAuditableMultiBallot,
    getLayoutProperties,
    getPoints,
    generateSampleAuditableBallot,
    checkIsBlank,
    IDecodedVoteContest,
    IDecodedVoteChoice,
    IBallotStyle,
    IContest,
    IAuditableSingleBallot,
    IAuditableMultiBallot,
    IContestLayoutProperties,
    verifyBallotSignature,
    verifyMultiBallotSignature,
    verifyAuditableBallotCiphertext,
    verifyAuditableMultiBallotCiphertext,
    ICountingAlgorithm,
    isPreferential,
    IVoterCredential,
    IVoterCredentialIssuer,
    verifyVoterCredential,
} from "@sequentech/ui-core"
import type {AcceptedVoterSignature} from "./voterSignature"

export interface IConfirmationBallot {
    ballot_hash: string
    /** The Ballot ID the Voting Portal showed: the short one under signed receipts. */
    ballot_id: string
    election_config: IBallotStyle
    decoded_questions: Array<IDecodedVoteContest>
    /** The verified voter signature and credential of the ballot, if it has them. */
    voter_signature?: AcceptedVoterSignature
}

export interface IBallotService {
    hashMultiBallot: (auditableBallot: IAuditableMultiBallot) => string
    hashBallot512: (auditableBallot: IAuditableSingleBallot) => string
    decodeAuditableBallot: (
        auditableBallot: IAuditableSingleBallot
    ) => Array<IDecodedVoteContest> | null
    decodeAuditableMultiBallot: (
        auditableBallot: IAuditableMultiBallot
    ) => Array<IDecodedVoteContest> | null
    getLayoutProperties: (question: IContest) => IContestLayoutProperties | null
    getPoints: (question: IContest, answer: IDecodedVoteChoice) => number | null
    generateSampleAuditableBallot: () => IAuditableSingleBallot | null
    checkIsBlank: (contest: IDecodedVoteContest) => boolean | null
    verifyBallotSignature: (
        ballot_id: string,
        election_id: string,
        content: IAuditableSingleBallot
    ) => boolean | null
    verifyMultiBallotSignature: (
        ballot_id: string,
        election_id: string,
        content: IAuditableMultiBallot
    ) => boolean | null
    verifyAuditableBallotCiphertext: (auditableBallot: IAuditableSingleBallot) => boolean
    verifyAuditableMultiBallotCiphertext: (auditableBallot: IAuditableMultiBallot) => boolean
    isPreferential: (countingAlgorithm?: ICountingAlgorithm) => boolean
    verifyVoterCredential: (
        credential: IVoterCredential,
        issuer: IVoterCredentialIssuer,
        tenantId: string,
        electionEventId: string,
        voterSigningPk: string
    ) => boolean
}

export const provideBallotService = (): IBallotService => ({
    hashMultiBallot,
    hashBallot512,
    decodeAuditableBallot,
    decodeAuditableMultiBallot,
    getLayoutProperties,
    getPoints,
    generateSampleAuditableBallot,
    checkIsBlank,
    verifyBallotSignature,
    verifyMultiBallotSignature,
    verifyAuditableBallotCiphertext,
    verifyAuditableMultiBallotCiphertext,
    isPreferential,
    verifyVoterCredential,
})
