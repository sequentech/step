// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Opens an audited ballot with the code from the voter's device (v43). The
// public record holds only the ballot's public part: the hashable ballot as
// the voter signed it, its ballot style, its hash, the voter's key and the
// ballot box's Tracking ID v3 answer. The audit code holds the ballot ID and
// the seed the voter's device drew. The checks, in order:
//
// 1. the hashable ballot hashes to the public part's hash;
// 2. the ballot box's answer verifies under the policy's VRF and log-time
//    keys (proof, ID and head0's signature), and its ID is the code's;
// 3. the seed opens every ciphertext of the ballot, which then decodes.
//
// Nothing is shown until all three pass. The seed never leaves this browser.

import * as sequentCore from "sequent-core"
import type {IDecodedVoteContest} from "@sequentech/ui-core"
import type {BallotTrackingV3, Policy} from "@vitrine/verify"
import {bytesToHex, hexToBytes} from "./auditQr"
import type {IVitrineSdk} from "./sdk"

export enum EAuditOutcome {
    /** All checks passed: the ballot is the code's, and the seed opened it. */
    VERIFIED = "verified",
    /** A check failed: the ballot is not the code's, or the seed doesn't open it. */
    MISMATCH = "mismatch",
    /** The checks could not run: nothing that says anything about the ballot. */
    NOT_VERIFIABLE = "not-verifiable",
}

/** Which check failed. */
export enum EAuditFailure {
    /** The hashable ballot doesn't hash to the public part's hash. */
    HASH = "hash",
    /** The ballot box's answer doesn't verify, or names another ID than the code. */
    TRACKING = "tracking",
    /** The seed doesn't open the ballot. */
    SEED = "seed",
}

export type TAudit =
    | {
          outcome: EAuditOutcome.VERIFIED
          selections: IDecodedVoteContest[]
          /** The ballot style, to show the selections with. */
          ballotStyle: unknown
          /** The ballot as opened: its ciphertexts with their plaintexts and
           * randomness, for the evidence file. */
          opened: unknown
      }
    | {outcome: EAuditOutcome.MISMATCH; failure: EAuditFailure}
    | {outcome: EAuditOutcome.NOT_VERIFIABLE}

/** An audited ballot's public part, as Step's ballot locator answers it. */
export interface IPublicPart {
    version: 1
    suite?: number
    ballot_hash: string
    /** The hashable ballot as the voter signed it, signature removed, as text. */
    hashable_ballot: string
    ballot_style: Record<string, unknown>
    /** base64 DER, or null for a ballot without a voter key. */
    voter_signing_pk?: string | null
    /** The ballot box's answer, with the log's signature of head0 (v43,
     * contract change of 2026-12-12 07:19). */
    tracking: TTrackingAnswer
}

/** The ballot box's tracking answer with `head_log_sig`, which the vendored
 * SDK's type may not have yet. */
export type TTrackingAnswer = BallotTrackingV3 & {head_log_sig?: string}

const isObject = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

/** The public part, when the value is one. */
export const asPublicPart = (value: unknown): IPublicPart | undefined => {
    const part = typeof value === "string" ? safeParse(value) : value
    if (
        !isObject(part) ||
        part.version !== 1 ||
        typeof part.ballot_hash !== "string" ||
        typeof part.hashable_ballot !== "string" ||
        !isObject(part.ballot_style) ||
        !isObject(part.tracking)
    ) {
        return undefined
    }
    return part as unknown as IPublicPart
}

const safeParse = (text: string): unknown => {
    try {
        return JSON.parse(text)
    } catch {
        return undefined
    }
}

type TBinding = (...args: unknown[]) => unknown

/** The sequent-core bindings this needs. */
export interface IOpenService {
    hashHashableBallot: (hashable: string) => string
    hashHashableMultiBallot: (hashable: string) => string
    openHashableBallotWithSeed: (hashable: string, style: string, seedHex: string) => unknown
    openHashableMultiBallotWithSeed: (hashable: string, style: string, seedHex: string) => unknown
}

const binding = (name: string): TBinding => {
    const fn = (sequentCore as unknown as Record<string, TBinding | undefined>)[name]
    if (typeof fn !== "function") throw new Error(`sequent-core has no ${name}`)
    return fn
}

export const provideOpenService = (): IOpenService => ({
    hashHashableBallot: (h) => binding("hash_hashable_ballot_js")(h) as string,
    hashHashableMultiBallot: (h) => binding("hash_hashable_multi_ballot_js")(h) as string,
    openHashableBallotWithSeed: (h, s, seed) =>
        binding("open_hashable_ballot_with_seed_js")(h, s, seed),
    openHashableMultiBallotWithSeed: (h, s, seed) =>
        binding("open_hashable_multi_ballot_with_seed_js")(h, s, seed),
})

// An Ed25519 SubjectPublicKeyInfo is this prefix and the 32-byte key.
const ED25519_SPKI_PREFIX = hexToBytes("302a300506032b6570032100")

/** The voter's key as DER SubjectPublicKeyInfo, as the ballot box commits to
 * it: raw 32 bytes or already DER, in base64. Empty without a key. */
export const voterKeyDer = (voterSigningPk: string | null | undefined): Uint8Array => {
    if (!voterSigningPk) return new Uint8Array(0)
    const bytes = Uint8Array.from(atob(voterSigningPk.trim()), (c) => c.charCodeAt(0))
    if (bytes.length === 32) {
        const der = new Uint8Array(ED25519_SPKI_PREFIX.length + 32)
        der.set(ED25519_SPKI_PREFIX, 0)
        der.set(bytes, ED25519_SPKI_PREFIX.length)
        return der
    }
    if (
        bytes.length === ED25519_SPKI_PREFIX.length + 32 &&
        ED25519_SPKI_PREFIX.every((b, i) => bytes[i] === b)
    ) {
        return bytes
    }
    throw new TypeError("the voter key is neither raw Ed25519 nor its SPKI")
}

export interface IOpenInput {
    policy: Policy
    eventId: string
    electionId: string
    part: IPublicPart
    /** The code's ballot ID, 32 bytes. */
    ballotId: Uint8Array
    /** The code's seed, 32 bytes. */
    seed: Uint8Array
    /** When the ballot box accepted the ballot, POSIX seconds: the proven
     * `received` entry's accepted_at. head0 is checked as fresh at that time,
     * not at the device's, so that an audit can be opened at any later time. */
    now?: number
}

/** A multi-contest hashable ballot holds its contests in one string. */
const isMulti = (hashable: string): boolean => {
    const parsed = safeParse(hashable)
    return isObject(parsed) && typeof parsed.contests === "string"
}

/** Runs the three checks and, only when all pass, decodes the ballot. A check
 * that can't run (a malformed public part, a policy without a VRF key) is no
 * evidence against the ballot, and is told apart from one that fails. */
export const openAuditedBallot = (
    sdk: IVitrineSdk,
    service: IOpenService,
    i: IOpenInput
): TAudit => {
    const notVerifiable = {outcome: EAuditOutcome.NOT_VERIFIABLE} as const
    const mismatch = (failure: EAuditFailure): TAudit => ({
        outcome: EAuditOutcome.MISMATCH,
        failure,
    })
    const {part} = i
    const multi = isMulti(part.hashable_ballot)
    let hash: string
    try {
        hash = (
            multi
                ? service.hashHashableMultiBallot(part.hashable_ballot)
                : service.hashHashableBallot(part.hashable_ballot)
        ).toLowerCase()
    } catch (error) {
        console.error("Failed to hash the audited ballot:", error)
        return notVerifiable
    }
    if (hash !== part.ballot_hash.trim().toLowerCase()) return mismatch(EAuditFailure.HASH)

    let digest: Uint8Array
    let voterKey: Uint8Array
    try {
        digest = hexToBytes(hash, 32)
        voterKey = voterKeyDer(part.voter_signing_pk)
    } catch {
        return notVerifiable
    }
    // The vendored SDK may not take `now` or read head_log_sig yet; a later
    // one does (SDK-REQUESTS.md).
    const tracking = sdk.verify.verifyTrackingAnswer({
        policy: i.policy,
        eventId: i.eventId,
        electionId: i.electionId,
        suite: 1,
        digest,
        voterKey,
        answer: part.tracking,
        ...(i.now === undefined ? {} : {now: i.now}),
    } as Parameters<typeof sdk.verify.verifyTrackingAnswer>[0])
    if (!tracking.ok) {
        return tracking.reason === "no-vrf-key" ? notVerifiable : mismatch(EAuditFailure.TRACKING)
    }
    if (bytesToHex(tracking.id) !== bytesToHex(i.ballotId)) {
        return mismatch(EAuditFailure.TRACKING)
    }

    let opened: unknown
    try {
        const style = JSON.stringify(part.ballot_style)
        const seed = bytesToHex(i.seed)
        opened = multi
            ? service.openHashableMultiBallotWithSeed(part.hashable_ballot, style, seed)
            : service.openHashableBallotWithSeed(part.hashable_ballot, style, seed)
    } catch {
        // The bindings fail when a ciphertext doesn't reproduce from the seed.
        return mismatch(EAuditFailure.SEED)
    }
    const result = typeof opened === "string" ? safeParse(opened) : opened
    if (!isObject(result) || !Array.isArray(result.decoded_contests)) return notVerifiable
    if (typeof result.ballot_hash === "string" && result.ballot_hash.toLowerCase() !== hash) {
        return mismatch(EAuditFailure.SEED)
    }
    return {
        outcome: EAuditOutcome.VERIFIED,
        selections: result.decoded_contests as IDecodedVoteContest[],
        ballotStyle: part.ballot_style,
        opened: result.auditable_ballot,
    }
}
