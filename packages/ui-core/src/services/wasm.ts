// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import SequentCoreLibInit, {
    IContestLayoutProperties,
    IDecodedVoteChoice,
    generate_sample_auditable_ballot_js,
    get_candidate_points_js,
    is_eligible_acclaimed_candidate_js,
    get_layout_properties_from_contest_js,
    set_hooks,
    get_default_consolidated_report_policy_js,
    get_default_language_detection_policy_js,
    get_default_decline_to_vote_policy_js,
    get_default_blank_ballots_policy_js,
    get_default_voting_screen_back_policy_js,
    get_voting_screen_back_policy_values_js,
    get_ballot_style_slates_js,
    get_ballot_style_slates_coverage_js,
    apply_slate_js,
    IVotingScreenBackPolicy,
} from "sequent-core"
import {
    sort_elections_list_js,
    sort_contests_list_js,
    sort_candidates_list_js,
    decode_auditable_ballot_js,
    decode_auditable_multi_ballot_js,
    to_hashable_ballot_js,
    to_hashable_multi_ballot_js,
    hash_auditable_ballot_js,
    hash_auditable_multi_ballot_js,
    encrypt_decoded_contest_js,
    encrypt_decoded_multi_contest_js,
    test_contest_reencoding_js,
    is_preferential_js,
    test_multi_contest_reencoding_js,
    get_write_in_available_characters_js,
    check_is_blank_js,
    sign_hashable_ballot_with_ephemeral_voter_signing_key_js,
    sign_hashable_multi_ballot_with_ephemeral_voter_signing_key_js,
    IDecodedVoteContest,
    check_voting_not_allowed_next,
    check_voting_error_dialog,
    verify_ballot_signature_js,
    verify_multi_ballot_signature_js,
    verify_auditable_ballot_ciphertext_js,
    verify_auditable_multi_ballot_ciphertext_js,
    verify_received_ballot_js,
    verify_ballot_log_proof_js,
    sign_ballot_cast_js,
    forget_voter_signing_key_js,
    verify_cast_receipt_js,
    ballot_voter_signing_bytes_js,
    multi_ballot_voter_signing_bytes_js,
    cast_statement_bytes_js,
    verify_voter_credential_js,
    normalize_ballot_id_js,
    get_default_duplicated_rank_policy_js,
    get_default_preference_gaps_policy_js,
} from "sequent-core"
import {
    CandidatesOrder,
    ContestsOrder,
    ElectionsOrder,
    IAuditableSingleBallot,
    IAuditableMultiBallot,
    IBallotBoxKey,
    IBallotStyle,
    ICandidate,
    ICastReceipt,
    IContest,
    IElection,
    IHashableSingleBallot,
    IHashableMultiBallot,
    IReceivedBallot,
    ISignedContent,
    ICountingAlgorithm,
    EDuplicatedRankPolicy,
    EPreferenceGapsPolicy,
    EConsolidatedReportPolicy,
    ELanguageDetectionPolicy,
    EDeclineToVotePolicy,
    EBlankBallotsPolicy,
    ISlatesConfig,
    ISlateCoverage,
    ISlate,
    ISlateChoices,
    IVoterCredential,
    IVoterCredentialIssuer,
} from ".."
import {SLATES_ANNOTATION} from "../types/Slates"

export type {
    IPermission,
    IRole,
    IUser,
    IDecodedVoteContest,
    IDecodedVoteChoice,
    IInvalidPlaintextError,
    IContestLayoutProperties,
} from "sequent-core"

export type BallotSelection = Array<IDecodedVoteContest>

// Create a variable to hold the singleton promise
let initializationPromise: Promise<void> | null = null

/**
 * Initializes the Sequent Core WASM library.
 * This function is a singleton and will only run the initialization once.
 * @returns A promise that resolves when the library is ready.
 */
export const initCore = (): Promise<void> => {
    // If the promise doesn't exist yet, create it
    if (!initializationPromise) {
        initializationPromise = SequentCoreLibInit()
            .then((_core) => {
                // The set_hooks function is often passed the core module itself
                set_hooks()
            })
            .catch((error) => {
                console.error("Error initializing SequentCoreLib:", error)
                // Re-throw the error to let consumers handle it
                throw error
            })
    }
    // Return the existing promise on subsequent calls
    return initializationPromise
}

export const sortElectionList = (
    elections: Array<IElection>,
    order?: ElectionsOrder,
    applyRandom?: boolean
): Array<IElection> => {
    try {
        if (!elections || !elections.length) return elections
        return sort_elections_list_js(elections, order, applyRandom)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const sortContestList = (
    contests: Array<IContest>,
    order?: ContestsOrder,
    applyRandom?: boolean
): Array<IContest> => {
    try {
        if (!contests || !contests.length) return contests
        return sort_contests_list_js(contests, order, applyRandom)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const sortCandidatesInContest = (
    candidates: Array<ICandidate>,
    order?: CandidatesOrder,
    applyRandom?: boolean
): Array<ICandidate> => {
    try {
        if (!candidates || !candidates.length) return candidates
        return sort_candidates_list_js(candidates, order, applyRandom)
    } catch (error) {
        console.log(error)
        throw error
    }
}

/**
 * Canonical eligibility policy for candidates elected by acclamation.
 * The implementation lives in Sequent Core and is shared with tally,
 * publication, the verifier, and IVR.
 */
export const isEligibleAcclaimedCandidate = (candidate: ICandidate): boolean => {
    try {
        return is_eligible_acclaimed_candidate_js(candidate)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const isPreferential = (countingAlgorithm?: ICountingAlgorithm): boolean => {
    if (!countingAlgorithm) return false
    try {
        return is_preferential_js(countingAlgorithm)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const toHashableBallot = (
    auditableBallot: IAuditableSingleBallot
): IHashableSingleBallot => {
    try {
        return to_hashable_ballot_js(auditableBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const toHashableMultiBallot = (
    auditableMultiBallot: IAuditableMultiBallot
): IHashableMultiBallot => {
    try {
        return to_hashable_multi_ballot_js(auditableMultiBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const hashBallot = (auditableBallot: IAuditableSingleBallot): string => {
    try {
        return hash_auditable_ballot_js(auditableBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const hashMultiBallot = (auditableMultiBallot: IAuditableMultiBallot): string => {
    try {
        return hash_auditable_multi_ballot_js(auditableMultiBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const encryptBallotSelection = (
    ballotSelection: BallotSelection,
    election: IBallotStyle
): IAuditableSingleBallot => {
    try {
        return encrypt_decoded_contest_js(ballotSelection, election)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const encryptMultiBallotSelection = (
    ballotSelection: BallotSelection,
    election: IBallotStyle
): IAuditableMultiBallot => {
    try {
        return encrypt_decoded_multi_contest_js(ballotSelection, election)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const signHashableBallot = (
    ballot_id: string,
    election_id: string,
    content: IAuditableSingleBallot
): ISignedContent => {
    try {
        return sign_hashable_ballot_with_ephemeral_voter_signing_key_js(
            ballot_id,
            election_id,
            content
        )
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const signHashableMultiBallot = (
    ballot_id: string,
    election_id: string,
    content: IAuditableMultiBallot
): ISignedContent => {
    try {
        return sign_hashable_multi_ballot_with_ephemeral_voter_signing_key_js(
            ballot_id,
            election_id,
            content
        )
    } catch (error) {
        console.log(error)
        throw error
    }
}

/*
 * Encodes and decodes the contest selection.
 * The result is getting the ballot selection back from sequent-core,
 * but this time with the invalid errors. Also this allows the system
 * to check that the ballot selection is the same.
 */
export const interpretContestSelection = (
    ballotSelection: BallotSelection,
    election: IBallotStyle
): BallotSelection => {
    try {
        return ballotSelection.map((contestSelection) =>
            test_contest_reencoding_js(contestSelection, election)
        )
    } catch (error) {
        console.log(error)
        throw error
    }
}

/*
 * Encodes and decodes the multi contest selection.
 * The result is getting the ballot selection back from sequent-core,
 * but this time with the invalid errors. Also this allows the system
 * to check that the multi ballot selection is the same.
 */
export const interpretMultiContestSelection = (
    ballotSelection: BallotSelection,
    election: IBallotStyle
): BallotSelection => {
    try {
        return test_multi_contest_reencoding_js(ballotSelection, election)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getWriteInAvailableCharacters = (
    contestSelection: IDecodedVoteContest,
    election: IBallotStyle
): number => {
    try {
        return get_write_in_available_characters_js(contestSelection, election)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const decodeAuditableBallot = (
    auditableBallot: IAuditableSingleBallot
): Array<IDecodedVoteContest> | null => {
    try {
        let decodedBallot = decode_auditable_ballot_js(auditableBallot)
        return decodedBallot as Array<IDecodedVoteContest>
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const decodeAuditableMultiBallot = (
    auditableBallot: IAuditableMultiBallot
): Array<IDecodedVoteContest> | null => {
    try {
        let decodedBallot = decode_auditable_multi_ballot_js(auditableBallot)
        return decodedBallot as Array<IDecodedVoteContest>
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const checkIsBlank = (contest: IDecodedVoteContest): boolean | null => {
    try {
        let is_blank: boolean = check_is_blank_js(contest)
        return is_blank
    } catch (error) {
        console.log(error)
        return null
    }
}

export const verifyBallotSignature = (
    ballot_id: string,
    election_id: string,
    content: IAuditableSingleBallot
): boolean | null => {
    try {
        let isVerified: boolean = verify_ballot_signature_js(ballot_id, election_id, content)
        return isVerified
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const verifyAuditableBallotCiphertext = (
    auditableBallot: IAuditableSingleBallot
): boolean => {
    try {
        let isConsistent: boolean = verify_auditable_ballot_ciphertext_js(auditableBallot)
        return isConsistent
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const verifyAuditableMultiBallotCiphertext = (
    auditableBallot: IAuditableMultiBallot
): boolean => {
    try {
        let isConsistent: boolean = verify_auditable_multi_ballot_ciphertext_js(auditableBallot)
        return isConsistent
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const verifyMultiBallotSignature = (
    ballot_id: string,
    election_id: string,
    content: IAuditableMultiBallot
): boolean | null => {
    try {
        let isVerified: boolean = verify_multi_ballot_signature_js(ballot_id, election_id, content)
        return isVerified
    } catch (error) {
        console.log(error)
        throw error
    }
}

// Returns the Ballot ID when the published ballot box key signed the receipt;
// throws otherwise.
export const verifyReceivedBallot = (
    ballotBoxKey: IBallotBoxKey,
    receivedBallot: IReceivedBallot
): string => {
    try {
        return verify_received_ballot_js(ballotBoxKey, receivedBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

// Signs "cast this Ballot ID" with the key that signed the election's ballot
// at review. Throws when that key is no longer in memory, as after a reload.
export const signBallotCast = (
    electionId: string,
    voterSigningPk: string,
    ballotId: string
): string => {
    try {
        return sign_ballot_cast_js(electionId, voterSigningPk, ballotId)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const forgetVoterSigningKey = (electionId: string): void => {
    try {
        forget_voter_signing_key_js(electionId)
    } catch (error) {
        console.log(error)
    }
}

// What a key the browser keeps signs for a ballot, in base64.
export const ballotVoterSigningBytes = (
    ballotId: string,
    electionId: string,
    auditableBallot: IAuditableSingleBallot
): string => {
    try {
        return ballot_voter_signing_bytes_js(ballotId, electionId, auditableBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const multiBallotVoterSigningBytes = (
    ballotId: string,
    electionId: string,
    auditableBallot: IAuditableMultiBallot
): string => {
    try {
        return multi_ballot_voter_signing_bytes_js(ballotId, electionId, auditableBallot)
    } catch (error) {
        console.log(error)
        throw error
    }
}

// What a key the browser keeps signs to cast a received ballot, in base64.
export const castStatementBytes = (electionId: string, ballotId: string): string => {
    try {
        return cast_statement_bytes_js(electionId, ballotId)
    } catch (error) {
        console.log(error)
        throw error
    }
}

// Throws unless the published issuer signed the credential for the event and
// the key.
export const verifyVoterCredential = (
    credential: IVoterCredential,
    issuer: IVoterCredentialIssuer,
    tenantId: string,
    electionEventId: string,
    voterSigningPk: string
): boolean => {
    try {
        return verify_voter_credential_js(
            credential,
            issuer,
            tenantId,
            electionEventId,
            voterSigningPk
        )
    } catch (error) {
        console.log(error)
        throw error
    }
}

// Throws unless the published ballot box key signed the cast receipt.
export const verifyCastReceipt = (
    ballotBoxKey: IBallotBoxKey,
    castReceipt: ICastReceipt
): boolean => {
    try {
        return verify_cast_receipt_js(ballotBoxKey, castReceipt)
    } catch (error) {
        console.log(error)
        throw error
    }
}

// Reads a typed Ballot ID the way the ballot box writes it; null when the text
// cannot be one.
export const normalizeBallotId = (typed: string): string | null => {
    try {
        return normalize_ballot_id_js(typed) ?? null
    } catch (error) {
        console.log(error)
        return null
    }
}

export const check_voting_not_allowed_next_bool = (
    contests: IContest[] | undefined,
    decodedContests: Record<string, IDecodedVoteContest>
): boolean => {
    try {
        return check_voting_not_allowed_next(contests, decodedContests)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const check_voting_error_dialog_bool = (
    contests: IContest[] | undefined,
    decodedContests: Record<string, IDecodedVoteContest>
): boolean => {
    try {
        return check_voting_error_dialog(contests, decodedContests)
    } catch (error) {
        console.log(error)
        throw error
    }
}

const hasSlates = (ballotStyle: IBallotStyle): boolean =>
    SLATES_ANNOTATION in (ballotStyle.election_annotations ?? {})

/**
 * The slates a ballot style carries, or null when its election has none.
 * Throws the list of problems (ISlateProblem) of an invalid configuration.
 */
export const getBallotStyleSlates = (ballotStyle: IBallotStyle): ISlatesConfig | null => {
    if (!hasSlates(ballotStyle)) {
        return null
    }
    try {
        return get_ballot_style_slates_js(ballotStyle) ?? null
    } catch (error) {
        console.log(error)
        throw error
    }
}

/**
 * What each slate covers of the contests of a ballot style, in the configured
 * order and without the slates that have no candidate in it. Null when the
 * election has no slates. Throws like `getBallotStyleSlates`.
 */
export const getBallotStyleSlatesCoverage = (
    ballotStyle: IBallotStyle
): Array<ISlateCoverage> | null => {
    if (!hasSlates(ballotStyle)) {
        return null
    }
    try {
        return get_ballot_style_slates_coverage_js(ballotStyle) ?? null
    } catch (error) {
        console.log(error)
        throw error
    }
}

/**
 * The selection that choosing a slate produces from the current one, and what
 * it changes. Throws the list of problems (ISlateProblem) of a slate that
 * cannot be applied; nothing is applied in that case.
 */
export const applySlate = (
    slate: ISlate,
    contests: IContest[],
    current: BallotSelection
): ISlateChoices => {
    try {
        return apply_slate_js(slate, contests, current)
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const hashBallot512 = (auditableBallot: IAuditableSingleBallot): string => {
    try {
        return hash_auditable_ballot_js(auditableBallot)
    } catch (e) {
        console.log(e)
        throw e
    }
}

export const getLayoutProperties = (question: IContest): IContestLayoutProperties | null => {
    try {
        let properties = get_layout_properties_from_contest_js(question)
        return (properties || null) as IContestLayoutProperties | null
    } catch (error) {
        console.log(error)
        return null
    }
}

export const getPoints = (question: IContest, answer: IDecodedVoteChoice): number | null => {
    try {
        let points: number | undefined = get_candidate_points_js(question, answer)
        return points ?? null
    } catch (error) {
        console.log(error)
        return null
    }
}

export const generateSampleAuditableBallot = (): IAuditableSingleBallot | null => {
    try {
        let auditableBallot: IAuditableSingleBallot = generate_sample_auditable_ballot_js()
        return auditableBallot
    } catch (error) {
        console.log(error)
        return null
    }
}

export const getDefaultDuplicatedRankPolicy = (): EDuplicatedRankPolicy => {
    try {
        return get_default_duplicated_rank_policy_js() as EDuplicatedRankPolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getDefaultPreferenceGapsPolicy = (): EPreferenceGapsPolicy => {
    try {
        return get_default_preference_gaps_policy_js() as EPreferenceGapsPolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getDefaultConsolidatedReportPolicy = (): EConsolidatedReportPolicy => {
    try {
        return get_default_consolidated_report_policy_js() as EConsolidatedReportPolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getDefaultLanguageDetectionPolicy = (): ELanguageDetectionPolicy => {
    try {
        return get_default_language_detection_policy_js() as ELanguageDetectionPolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getDefaultDeclineToVotePolicy = (): EDeclineToVotePolicy => {
    try {
        return get_default_decline_to_vote_policy_js() as EDeclineToVotePolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getDefaultBlankBallotsPolicy = (): EBlankBallotsPolicy => {
    try {
        return get_default_blank_ballots_policy_js() as EBlankBallotsPolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getDefaultVotingScreenBackPolicy = (): IVotingScreenBackPolicy => {
    try {
        return get_default_voting_screen_back_policy_js() as IVotingScreenBackPolicy
    } catch (error) {
        console.log(error)
        throw error
    }
}

export const getVotingScreenBackPolicyValues = (): IVotingScreenBackPolicy[] => {
    try {
        return get_voting_screen_back_policy_values_js() as IVotingScreenBackPolicy[]
    } catch (error) {
        console.log(error)
        throw error
    }
}

export enum ECastVoteSealPolicy {
    NOT_SEALED = "NOT_SEALED",
    SEALED = "SEALED",
}

/** Whether the event seals its cast votes; `key_entry` is its signed key pin entry, checked by the verifier. */
export type CastVoteSealTrust =
    | {policy: ECastVoteSealPolicy.NOT_SEALED}
    | {policy: ECastVoteSealPolicy.SEALED; key_entry: string}

export interface BallotPrivacyTrust {
    tenant_id: string
    election_event_id: string
    election_id: string
    system_public_key: string
    ballot_box_key: IBallotBoxKey
    /** Absent reads as not sealed: a sealed ballot is then refused. */
    cast_vote_seal?: CastVoteSealTrust
}

export interface BallotPrivacyProof {
    ballot_id: string
    pseudonym: string
    voting_channel: string
    received_entry: string | null
    cast_entry: string | null
}

export type BallotPrivacyCheckStatus = "passed" | "failed" | "pending"
export interface BallotPrivacyReport {
    checks: {
        binding: BallotPrivacyCheckStatus
        received: BallotPrivacyCheckStatus
        ballotId: BallotPrivacyCheckStatus
        cast: BallotPrivacyCheckStatus
    }
}

/** Trusted keys must come from published configuration, separately from proof entries. */
export const verifyBallotLogProof = (
    trusted: BallotPrivacyTrust,
    proof: BallotPrivacyProof
): BallotPrivacyReport => verify_ballot_log_proof_js(trusted, proof)
