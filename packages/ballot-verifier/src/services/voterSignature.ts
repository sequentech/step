// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    IAuditableBallot,
    IAuditableMultiBallot,
    IAuditableSingleBallot,
    IBallotStyle,
} from "@sequentech/ui-core"
import type {IBallotService} from "./BallotService"
import {EBallotEncoding} from "./ballotCiphertextVerification"

/**
 * What the verifier makes of an audited ballot's voter signature and of the
 * credential that binds the signing key to a voter of the election event.
 * Only UNSIGNED, SIGNED and CREDENTIALED let the ballot through.
 */
export enum EVoterSignatureCheck {
    /** No voter signature, in an event that does not require one. */
    UNSIGNED = "UNSIGNED",
    /** A valid voter signature, without a credential. */
    SIGNED = "SIGNED",
    /** A valid voter signature and a valid credential for its key. */
    CREDENTIALED = "CREDENTIALED",
    /** The event requires a signature and a credential, and one is missing. */
    MISSING = "MISSING",
    /** The signature or the credential does not verify, or cannot be checked. */
    INVALID = "INVALID",
}

/** What the published ballot style requires of an audited ballot's voter signature. */
export enum EVoterSignatureRequirement {
    /** A voter signature or credential is checked when the ballot has one. */
    WHEN_PRESENT = "WHEN_PRESENT",
    /** The ballot must carry a voter signature and a credential for its key. */
    SIGNATURE_AND_CREDENTIAL = "SIGNATURE_AND_CREDENTIAL",
}

export type AcceptedVoterSignature =
    | EVoterSignatureCheck.UNSIGNED
    | EVoterSignatureCheck.SIGNED
    | EVoterSignatureCheck.CREDENTIALED

/**
 * Checks the voter signature of an audited ballot, then its credential. The
 * signature covers the ballot as uploaded, so `auditableBallot` is the file.
 * The credential must come from the issuer that the published `ballotStyle`
 * names, never from one the file carries. When the `requirement` is
 * SIGNATURE_AND_CREDENTIAL, a ballot that lacks the signature or the
 * credential is MISSING.
 */
export const checkVoterSignature = (
    ballotService: Pick<
        IBallotService,
        "verifyBallotSignature" | "verifyMultiBallotSignature" | "verifyVoterCredential"
    >,
    auditableBallot: IAuditableBallot,
    ballotStyle: IBallotStyle,
    ballotHash: string,
    encoding: EBallotEncoding,
    requirement: EVoterSignatureRequirement
): EVoterSignatureCheck => {
    const {
        voter_signing_pk: voterSigningPk,
        voter_ballot_signature: voterBallotSignature,
        voter_credential: voterCredential,
    } = auditableBallot
    if (
        EVoterSignatureRequirement.SIGNATURE_AND_CREDENTIAL === requirement &&
        (voterSigningPk == null || voterBallotSignature == null || voterCredential == null)
    ) {
        return EVoterSignatureCheck.MISSING
    }
    // sequent-core also rejects a signature without its public key, and the reverse.
    if (voterSigningPk == null && voterBallotSignature == null) {
        // A credential vouches for the key that signed the ballot.
        return voterCredential == null
            ? EVoterSignatureCheck.UNSIGNED
            : EVoterSignatureCheck.INVALID
    }
    try {
        const signatureVerified =
            encoding === EBallotEncoding.MULTI_CONTEST
                ? ballotService.verifyMultiBallotSignature(
                      ballotHash,
                      ballotStyle.election_id,
                      auditableBallot as IAuditableMultiBallot
                  )
                : ballotService.verifyBallotSignature(
                      ballotHash,
                      ballotStyle.election_id,
                      auditableBallot as IAuditableSingleBallot
                  )
        if (signatureVerified !== true) {
            return EVoterSignatureCheck.INVALID
        }
        if (voterCredential == null) {
            return EVoterSignatureCheck.SIGNED
        }
        const issuer = ballotStyle.voter_credential_issuer
        if (!issuer || !voterSigningPk) {
            return EVoterSignatureCheck.INVALID
        }
        const credentialVerified = ballotService.verifyVoterCredential(
            voterCredential,
            issuer,
            ballotStyle.tenant_id,
            ballotStyle.election_event_id,
            voterSigningPk
        )
        return credentialVerified === true
            ? EVoterSignatureCheck.CREDENTIALED
            : EVoterSignatureCheck.INVALID
    } catch (error) {
        console.log(error)
        return EVoterSignatureCheck.INVALID
    }
}
