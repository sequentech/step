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
    forgetVoterSigningKey,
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
import {encryptBallotSelectionWithSeed, encryptMultiBallotSelectionWithSeed} from "./auditSeed"

export interface IBallotService {
    toHashableBallot: (auditableBallot: IAuditableSingleBallot) => IHashableSingleBallot
    toHashableMultiBallot: (auditableBallot: IAuditableMultiBallot) => IHashableMultiBallot
    hashBallot: (auditableBallot: IAuditableSingleBallot) => string
    hashMultiBallot: (auditableBallot: IAuditableMultiBallot) => string
    /** With an audit seed (64 hex digits), every ciphertext's randomness
     * comes from it, so that the seed opens the ballot after an audit. */
    encryptBallotSelection: (
        ballotSelection: BallotSelection,
        election: IBallotStyle,
        auditSeed?: string
    ) => IAuditableSingleBallot
    encryptMultiBallotSelection: (
        ballotSelection: BallotSelection,
        election: IBallotStyle,
        auditSeed?: string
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
}

export const provideBallotService = (): IBallotService => ({
    toHashableBallot,
    toHashableMultiBallot,
    hashBallot,
    hashMultiBallot,
    encryptBallotSelection: (selection, election, auditSeed) =>
        auditSeed
            ? encryptBallotSelectionWithSeed(selection, election, auditSeed)
            : encryptBallotSelection(selection, election),
    encryptMultiBallotSelection: (selection, election, auditSeed) =>
        auditSeed
            ? encryptMultiBallotSelectionWithSeed(selection, election, auditSeed)
            : encryptMultiBallotSelection(selection, election),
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
})
