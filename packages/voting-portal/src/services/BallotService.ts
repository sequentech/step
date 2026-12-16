// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    toHashableBallot,
    toHashableMultiBallot,
    hashBallot,
    hashMultiBallot,
    encryptBallotSelection,
    encryptMultiBallotSelection,
    interpretContestSelection,
    isPreferential,
    interpretMultiContestSelection,
    getWriteInAvailableCharacters,
    decodeAuditableBallot,
    decodeAuditableMultiBallot,
    checkIsBlank,
    signHashableBallot,
    signHashableMultiBallot,
    verifyReceivedBallot,
    signBallotCast,
    verifyCastReceipt,
    forgetVoterSigningKey as forgetWasmVoterSigningKey,
    ballotVoterSigningBytes,
    multiBallotVoterSigningBytes,
    castStatementBytes,
    verifyVoterCredential,
    IVoterCredential,
    IVoterCredentialIssuer,
    IDecodedVoteContest,
    IBallotBoxKey,
    IBallotStyle,
    ICastReceipt,
    IReceivedBallot,
    IAuditableBallot,
    IAuditableSingleBallot,
    IAuditableMultiBallot,
    IHashableBallot,
    IHashableSingleBallot,
    IHashableMultiBallot,
    ISignedContent,
    IContest,
    BallotSelection,
    ICountingAlgorithm,
} from "@sequentech/ui-core"
import {forgetBrowserVoterKey} from "./BrowserVoterKey"

export interface IBallotService {
    toHashableBallot: (auditableBallot: IAuditableSingleBallot) => IHashableSingleBallot
    toHashableMultiBallot: (auditableBallot: IAuditableMultiBallot) => IHashableMultiBallot
    hashBallot: (auditableBallot: IAuditableSingleBallot) => string
    hashMultiBallot: (auditableBallot: IAuditableMultiBallot) => string
    encryptBallotSelection: (
        ballotSelection: BallotSelection,
        election: IBallotStyle
    ) => IAuditableSingleBallot
    encryptMultiBallotSelection: (
        ballotSelection: BallotSelection,
        election: IBallotStyle
    ) => IAuditableMultiBallot
    interpretContestSelection: (
        contestSelection: Array<IDecodedVoteContest>,
        election: IBallotStyle
    ) => Array<IDecodedVoteContest>
    interpretMultiContestSelection: (
        contestSelections: Array<IDecodedVoteContest>,
        election: IBallotStyle
    ) => Array<IDecodedVoteContest>
    getWriteInAvailableCharacters: (
        contestSelection: IDecodedVoteContest,
        election: IBallotStyle
    ) => number
    decodeAuditableBallot: (
        auditableBallot: IAuditableSingleBallot
    ) => Array<IDecodedVoteContest> | null
    decodeAuditableMultiBallot: (
        auditableBallot: IAuditableMultiBallot
    ) => Array<IDecodedVoteContest> | null
    checkIsBlank: (contest: IDecodedVoteContest) => boolean | null
    signHashableBallot: (
        ballotId: string,
        electionId: string,
        hashableBallot: IAuditableSingleBallot
    ) => ISignedContent | null
    signHashableMultiBallot: (
        ballotId: string,
        electionId: string,
        hashableBallot: IAuditableMultiBallot
    ) => ISignedContent | null
    isPreferential: (countingAlgorithm?: ICountingAlgorithm) => boolean
    verifyReceivedBallot: (ballotBoxKey: IBallotBoxKey, receivedBallot: IReceivedBallot) => string
    signBallotCast: (electionId: string, voterSigningPk: string, ballotId: string) => string
    verifyCastReceipt: (ballotBoxKey: IBallotBoxKey, castReceipt: ICastReceipt) => boolean
    forgetVoterSigningKey: (electionId: string) => void
    ballotVoterSigningBytes: (
        ballotId: string,
        electionId: string,
        auditableBallot: IAuditableSingleBallot
    ) => string
    multiBallotVoterSigningBytes: (
        ballotId: string,
        electionId: string,
        auditableBallot: IAuditableMultiBallot
    ) => string
    castStatementBytes: (electionId: string, ballotId: string) => string
    verifyVoterCredential: (
        credential: IVoterCredential,
        issuer: IVoterCredentialIssuer,
        tenantId: string,
        electionEventId: string,
        voterSigningPk: string
    ) => boolean
}

// Forgets the key that signed the election's ballot, whichever kept it.
const forgetVoterSigningKey = (electionId: string): void => {
    forgetWasmVoterSigningKey(electionId)
    forgetBrowserVoterKey(electionId)
}

export const provideBallotService = (): IBallotService => ({
    toHashableBallot,
    toHashableMultiBallot,
    hashBallot,
    hashMultiBallot,
    encryptBallotSelection,
    encryptMultiBallotSelection,
    interpretContestSelection,
    interpretMultiContestSelection,
    getWriteInAvailableCharacters,
    decodeAuditableBallot,
    decodeAuditableMultiBallot,
    checkIsBlank,
    signHashableBallot,
    signHashableMultiBallot,
    isPreferential,
    verifyReceivedBallot,
    signBallotCast,
    verifyCastReceipt,
    forgetVoterSigningKey,
    ballotVoterSigningBytes,
    multiBallotVoterSigningBytes,
    castStatementBytes,
    verifyVoterCredential,
})
