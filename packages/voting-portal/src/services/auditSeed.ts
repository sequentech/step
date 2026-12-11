// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The audit seed (v43 plan, section 3.7): 32 random bytes per ballot from
// which the encryption derives each ciphertext's randomness, so that one seed
// opens the ballot on a second device after an audit. It stays in this page's
// memory (the store), never in localStorage or sessionStorage, and is dropped
// with the ballot when it is cast.

import * as sequentCore from "sequent-core"
import type {
    BallotSelection,
    IAuditableMultiBallot,
    IAuditableSingleBallot,
    IBallotStyle,
} from "@sequentech/ui-core"
import {bytesToHex} from "./vitrine/auditQr"

/** A fresh seed, 64 hex digits. */
export const newAuditSeed = (
    random: (bytes: Uint8Array) => Uint8Array = (bytes) => crypto.getRandomValues(bytes)
): string => bytesToHex(random(new Uint8Array(32)))

/** The seeded encryption the sequent-core package exports (v43). */
interface ISeededCore {
    encrypt_decoded_contest_with_seed_js?: (
        selection: unknown,
        election: unknown,
        seedHex: string
    ) => unknown
    encrypt_decoded_multi_contest_with_seed_js?: (
        selection: unknown,
        election: unknown,
        seedHex: string
    ) => unknown
}

const core = (): ISeededCore => sequentCore as unknown as ISeededCore

const missing = () => new Error("This sequent-core package cannot encrypt with an audit seed")

export const encryptBallotSelectionWithSeed = (
    ballotSelection: BallotSelection,
    election: IBallotStyle,
    seedHex: string
): IAuditableSingleBallot => {
    const encrypt = core().encrypt_decoded_contest_with_seed_js
    if (!encrypt) throw missing()
    return encrypt(ballotSelection, election, seedHex) as IAuditableSingleBallot
}

export const encryptMultiBallotSelectionWithSeed = (
    ballotSelection: BallotSelection,
    election: IBallotStyle,
    seedHex: string
): IAuditableMultiBallot => {
    const encrypt = core().encrypt_decoded_multi_contest_with_seed_js
    if (!encrypt) throw missing()
    return encrypt(ballotSelection, election, seedHex) as IAuditableMultiBallot
}
