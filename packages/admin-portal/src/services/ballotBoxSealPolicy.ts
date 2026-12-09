// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** The `do-not-seal` value of `EBallotBoxSealPolicy`, without importing ui-core. */
const DO_NOT_SEAL = "do-not-seal"

/**
 * Whether an election event seals its ballot boxes at close, from its
 * presentation (an object, or its JSON text). Sealing is the default: only
 * `do-not-seal` turns it off, as the server and the database lock read it.
 * The portal reads no seals of an event that doesn't seal.
 */
export const isSealAtClose = (presentation: unknown): boolean => {
    let value = presentation
    if (typeof value === "string") {
        try {
            value = JSON.parse(value)
        } catch {
            return true
        }
    }
    return !(
        !!value &&
        typeof value === "object" &&
        (value as {ballot_box_seal_policy?: unknown}).ballot_box_seal_policy === DO_NOT_SEAL
    )
}

/** The values of `EBallotBoxSealRecordPolicy`, without importing ui-core. */
export type SealRecordPolicyValue = "restricted" | "public"

/**
 * The effective Seal Record Publication policy of an event presentation:
 * `public` only when set to it, else `restricted` (the default), as the
 * server and the database lock read it.
 */
export const effectiveSealRecordPolicy = (presentation: unknown): SealRecordPolicyValue =>
    !!presentation &&
    typeof presentation === "object" &&
    (presentation as {ballot_box_seal_record_policy?: unknown}).ballot_box_seal_record_policy ===
        "public"
        ? "public"
        : "restricted"
