// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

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

export type AcceptedVoterSignature =
    | EVoterSignatureCheck.UNSIGNED
    | EVoterSignatureCheck.SIGNED
    | EVoterSignatureCheck.CREDENTIALED
