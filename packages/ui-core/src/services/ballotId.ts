// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {EReceiptsPolicy} from "../types/ElectionEventPresentation"
import type {IBallotStyle} from "../types/CoreTypes"
import {normalizeBallotId} from "./wasm"

/** Crockford's base32, the ballot box's alphabet (`ballot_receipt.rs` in sequent-core). */
const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
const CHARACTERS = 8
const GROUP = 4
/** 40 bits, as the ballot box takes from its digest: 10 hexadecimal digits. */
const PREFIX = /^[0-9a-fA-F]{10}/
/** A ballot hash: SHA-256 or SHA-512 in hexadecimal. */
const BALLOT_HASH = /^[0-9a-fA-F]{64}([0-9a-fA-F]{64})?$/

/**
 * A Ballot ID in the ballot box's format, made from the first 40 bits of a ballot hash the
 * way `format_ballot_id` makes one from the first 40 bits of its digest: eight characters
 * of Crockford's base32 in two groups, FTBE-MHRX. `null` when the hash is not one.
 *
 * Only for a ballot the ballot box never sees, such as a preview's or a demo vote's: a
 * real Ballot ID follows from the ballot box's signature, which nothing in the browser can
 * predict.
 */
export const sampleBallotId = (ballotHash: string): string | null => {
    const prefix = PREFIX.exec(ballotHash)?.[0]
    if (!prefix) return null
    // 40 bits are exact in a double.
    const bits = parseInt(prefix, 16)
    let characters = ""
    for (let position = CHARACTERS - 1; position >= 0; position--) {
        characters += ALPHABET[Math.floor(bits / 2 ** (5 * position)) % 32]
    }
    return `${characters.slice(0, GROUP)}-${characters.slice(GROUP)}`
}

/** Whether the ballot box signs a receipt, with its short Ballot ID, for this ballot style. */
export const isSignedReceiptsStyle = (ballotStyle?: IBallotStyle): boolean =>
    ballotStyle?.election_event_presentation?.receipts?.policy ===
    EReceiptsPolicy.SIGNED_BY_BALLOT_BOX

/** A ballot hash in its long form: hexadecimal digits only. */
export const isBallotHash = (text: string): boolean => BALLOT_HASH.test(text.trim())

/**
 * Whether what the voter typed is this ballot's Ballot ID. The short Ballot ID is read the
 * way the ballot box reads one (any case, with or without the dash, O as 0, I and L as 1).
 * The long ballot hash, which earlier releases showed, is still accepted for that ballot.
 */
export const isMatchingBallotId = (
    ballot: {ballotId: string; ballotHash: string},
    typed: string
): boolean => {
    const text = typed.trim()
    if (!text) return false
    if (isBallotHash(text)) return text.toLowerCase() === ballot.ballotHash.toLowerCase()
    if (text === ballot.ballotId) return true
    const normalized = normalizeBallotId(text)
    return normalized !== null && normalized === ballot.ballotId
}
