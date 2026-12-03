// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {normalizeBallotId} from "@sequentech/ui-core"
import {isReceivedAtReview} from "../hooks/useReceiveBallot"
import type {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"

/** Crockford's base32, the ballot box's alphabet (`ballot_receipt.rs` in sequent-core). */
const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
const CHARACTERS = 8
/** 40 bits, as the ballot box takes from its digest: 10 hexadecimal digits. */
const PREFIX = /^[0-9a-fA-F]{10}/

/**
 * A Ballot ID in the ballot box's format, made from the first 40 bits of a ballot hash the
 * way `format_ballot_id` makes one from the first 40 bits of its digest: eight characters
 * of Crockford's base32 in two groups, FTBE-MHRX. sequent-core's own reader
 * (`normalizeBallotId`) writes the groups, so a sample cannot differ from a real one in
 * length, alphabet or grouping. `null` when the hash is not one.
 *
 * Only for a ballot the ballot box never sees, such as a preview's: a real Ballot ID
 * follows from the ballot box's signature, which nothing in the browser can predict.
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
    return normalizeBallotId(characters)
}

/**
 * The Ballot ID shown for a ballot that never reaches the ballot box: a preview, or a
 * demo vote. A real ballot under signed receipts shows the ID the ballot box signed, so
 * this one shows a sample in that format; without receipts the real ID is the ballot
 * hash, and so is this one.
 */
export const offBallotBoxBallotId = (
    ballotStyle: IBallotStyle | undefined,
    ballotHash: string
): string => (isReceivedAtReview(ballotStyle) && sampleBallotId(ballotHash)) || ballotHash
