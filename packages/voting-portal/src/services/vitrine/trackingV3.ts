// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Tracking ID v3 (v43 plan, sections 3.2 to 3.4 and 3.10): the device commits
// to its ballot's hash, the voter's key and a log head it verified (head0);
// the ballot box answers with a VRF proof over that commitment; the device
// checks the proof with the key sealed in the policy and only then shows the
// code. The check itself is @vitrine/verify's `verifyTrackingAnswer`.

import type {BallotTrackingV3, Policy} from "@vitrine/verify"
import type {checkpoints} from "@vitrine/verify/pure"
import {hexToBytes} from "./auditQr"
import type {ITransparency} from "./presentation"
import type {IVitrineSdk} from "./sdk"
import {ETransparencyMode, EVitrineLog} from "./types"

/** The ballot box's answer, with `head_log_sig` (the log's own signature of
 * head0, base64), which the vendored SDK's type may not name yet. */
export type TTrackingAnswer = BallotTrackingV3 & {head_log_sig?: string}

/** The fields of a ballots/v2 `received` entry that only it has, as strings
 * (they ride in the session with the received ballot). */
export interface ITrackingTail {
    suite: 1
    commit: string
    headSize: string
    headRoot: string
    headTime: string
    headSig: string
    vrfProof: string
    /** The log's own signature of head0's checkpoint body, base64 (field 12
     * of the entry). */
    headLogSig?: string
}

/** A Tracking ID this device has checked. */
export interface IVerifiedTracking {
    /** The full Tracking ID in groups of four. */
    trackingId: string
    /** 8, or 12 from about a million ballots. */
    shortLen: 8 | 12
    /** The ballot ID: the Tracking ID's 32 bytes as 64 lowercase hex digits. */
    digest: string
    /** For the `received` entry the portal expects in the log. */
    tail: ITrackingTail
}

export type TTrackingFailure =
    | "proof"
    | "id"
    | "head-sig"
    | "head-older"
    | "no-vrf-key"
    | "input"
    /** The ballot box gave no v3 answer where one is required. */
    | "missing"
    /** Transparency is on, but no sealed policy is pinned to check with. */
    | "unpinned"
    /** The answer's head0 is not the one this device sent, and the log does
     * not prove that it extends the sent one (or can't be asked). */
    | "head-split"
    | "head-unproven"

export type TTrackingCheck =
    | {ok: true; tracking: IVerifiedTracking}
    | {ok: false; reason: TTrackingFailure}

// An Ed25519 SubjectPublicKeyInfo is this prefix and the 32-byte key.
const ED25519_SPKI_PREFIX = hexToBytes("302a300506032b6570032100")

const fromBase64 = (text: string): Uint8Array => {
    const raw = atob(text.trim())
    return Uint8Array.from(raw, (c) => c.charCodeAt(0))
}

/** The voter's key as DER SubjectPublicKeyInfo, as the ballot box commits to
 * it: the portal's base64 key is either the raw 32 bytes or already DER.
 * Empty when the ballot has no voter key. Throws on anything else. */
export const voterKeyDer = (voterSigningPk: string | null | undefined): Uint8Array => {
    if (!voterSigningPk) return new Uint8Array(0)
    const bytes = fromBase64(voterSigningPk)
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

/** Whether the policy's ballots log has a `vrf` key: then its entries are
 * ballots/v2 and the ballot box answers with a v3 Tracking ID. */
export const hasVrfKey = (policy: Policy | undefined): boolean =>
    !!policy?.logs.get(EVitrineLog.BALLOTS)?.vrf

/** Whether the policy's ballots log writes ballots/v2 entries now. */
export const isBallotsV2 = (sdk: IVitrineSdk, policy: Policy | undefined): boolean => {
    const profiles = policy?.logs.get(EVitrineLog.BALLOTS)?.profiles ?? []
    const last = profiles[profiles.length - 1]
    return last?.tag === sdk.verify.ELECTION_TAG_V2
}

export interface ICheckTrackingInput {
    policy: Policy
    eventId: string
    electionId: string
    /** The ballot's hash, 64 hex digits (suite 1's digest). */
    ballotHash: string
    voterSigningPk?: string | null
    /** The checkpoint this device verified and sent as head0. */
    sentHead?: checkpoints.Checkpoint
    answer: TTrackingAnswer
    /** The time to judge head0's age by, POSIX seconds (default the clock). */
    now?: number
}

/** Checks the ballot box's answer before the code is shown. Never throws. */
export const checkTrackingAnswer = (sdk: IVitrineSdk, i: ICheckTrackingInput): TTrackingCheck => {
    let digest: Uint8Array
    let voterKey: Uint8Array
    try {
        digest = hexToBytes(i.ballotHash, 32)
        voterKey = voterKeyDer(i.voterSigningPk)
    } catch {
        return {ok: false, reason: "input"}
    }
    const result = sdk.verify.verifyTrackingAnswer({
        policy: i.policy,
        log: EVitrineLog.BALLOTS,
        eventId: i.eventId,
        electionId: i.electionId,
        suite: 1,
        digest,
        voterKey,
        ...(i.sentHead ? {sentHead: i.sentHead} : {}),
        answer: i.answer,
        ...(i.now === undefined ? {} : {now: i.now}),
    } as Parameters<IVitrineSdk["verify"]["verifyTrackingAnswer"]>[0])
    if (!result.ok) return {ok: false, reason: result.reason}
    const hex = sdk.pure.encoding.hexEncode
    return {
        ok: true,
        tracking: {
            trackingId: result.trackingId,
            shortLen: result.shortLen,
            digest: hex(result.id),
            tail: {
                suite: 1,
                commit: hex(result.commit),
                headSize: result.headSize.toString(),
                headRoot: hex(result.headRoot),
                headTime: result.headTime.toString(),
                headSig: i.answer.head_sig,
                vrfProof: i.answer.vrf_proof.toLowerCase(),
                ...(i.answer.head_log_sig ? {headLogSig: i.answer.head_log_sig} : {}),
            },
        },
    }
}

/** When the ballot box answered with a head0 other than the one this device
 * sent (the box may use its own, newer checkpoint), the log must prove that
 * the answered head extends the sent one (a consistency proof), or the answer
 * is refused: this limits the box's freedom to pick head0. The answered head
 * is signed by the log (verifyTrackingAnswer checked head_log_sig). An
 * unchanged head needs no proof. */
export const proveAnsweredHead = async (
    sdk: IVitrineSdk,
    i: {
        policy: Policy
        sentHead: checkpoints.Checkpoint
        tracking: IVerifiedTracking
        fetch?: typeof fetch
        signal?: AbortSignal
    }
): Promise<TTrackingCheck> => {
    const tail = i.tracking.tail
    let size: bigint
    let root: Uint8Array
    try {
        size = BigInt(tail.headSize)
        root = hexToBytes(tail.headRoot, 32)
    } catch {
        return {ok: false, reason: "input"}
    }
    const hex = sdk.pure.encoding.hexEncode
    if (size === i.sentHead.size && hex(root) === hex(i.sentHead.root)) {
        return {ok: true, tracking: i.tracking}
    }
    let answer: "ok" | "split" | "unavailable"
    try {
        answer = await sdk.verify.proveHead0Extends({
            policy: i.policy,
            log: EVitrineLog.BALLOTS,
            head: {size: i.sentHead.size, root: i.sentHead.root},
            checkpoint: {...i.sentHead, size, root},
            ...(i.fetch ? {fetch: i.fetch} : {}),
            ...(i.signal ? {signal: i.signal} : {}),
        })
    } catch {
        answer = "unavailable"
    }
    if (answer === "ok") return {ok: true, tracking: i.tracking}
    return {ok: false, reason: answer === "split" ? "head-split" : "head-unproven"}
}

/** Whether the event's transparency is on (public or private). */
export const isTransparencyOn = (transparency: ITransparency | undefined): boolean =>
    !!transparency && transparency.mode !== ETransparencyMode.DISABLED

export enum ETrackingDecision {
    /** Check the answer with the policy's VRF key. */
    CHECK = "check",
    /** No policy at all (transparency off): check what can be checked
     * without a key (checkTrackingWithoutKey). */
    CHECK_WITHOUT_KEY = "check-without-key",
    /** A ballot box with no v3 answer under a policy without a VRF key, or
     * without transparency: the v1 ID. */
    LEGACY = "legacy",
    /** No code can be shown. */
    PROBLEM = "problem",
}

export type TTrackingDecision =
    | {kind: Exclude<ETrackingDecision, ETrackingDecision.PROBLEM>}
    | {kind: ETrackingDecision.PROBLEM; reason: TTrackingFailure}

/** How the portal gets the code it shows, failing closed: with transparency
 * on, a code needs a pinned policy; with a VRF key in it, a code needs a v3
 * answer that verifies under it; a v3 answer under a policy without a VRF key
 * can't be checked, so no code. Only a policy without a VRF key and no v3
 * answer (or an event without transparency and no answer) keeps v1's ID. */
export const trackingDecision = (i: {
    transparencyOn: boolean
    policy: Policy | undefined
    hasAnswer: boolean
}): TTrackingDecision => {
    if (i.transparencyOn && !i.policy) return {kind: ETrackingDecision.PROBLEM, reason: "unpinned"}
    const keyed = hasVrfKey(i.policy)
    if (!i.hasAnswer) {
        return keyed
            ? {kind: ETrackingDecision.PROBLEM, reason: "missing"}
            : {kind: ETrackingDecision.LEGACY}
    }
    if (keyed) return {kind: ETrackingDecision.CHECK}
    if (i.transparencyOn) return {kind: ETrackingDecision.PROBLEM, reason: "no-vrf-key"}
    return {kind: ETrackingDecision.CHECK_WITHOUT_KEY}
}

/** For an event with no sealed policy (transparency off), where no VRF key is
 * pinned: what can be checked without it. c is the device's own (its ballot,
 * its key, the answer's head0) and the ID is `H(c, r(proof))`, so the code is
 * still this ballot's and no other; the proof itself can't be checked. */
export const checkTrackingWithoutKey = (
    sdk: IVitrineSdk,
    i: Omit<ICheckTrackingInput, "policy" | "sentHead">
): TTrackingCheck => {
    try {
        const a = i.answer
        if (a.suite !== 1) return {ok: false, reason: "id"}
        const headSize = BigInt(a.head_size)
        const headRoot = hexToBytes(a.head_root, 32)
        const c = sdk.verify.commitV3({
            eventId: i.eventId,
            electionId: i.electionId,
            suite: 1,
            digest: hexToBytes(i.ballotHash, 32),
            voterKey: voterKeyDer(i.voterSigningPk),
            headSize,
            headRoot,
        })
        const hex = sdk.pure.encoding.hexEncode
        if (hex(c) !== a.commit.toLowerCase()) return {ok: false, reason: "id"}
        const id = sdk.verify.trackingIdV3(c, sdk.verify.vrfOutput(hexToBytes(a.vrf_proof, 96)))
        if (hex(sdk.verify.decodeTrackingId(a.tracking_id)) !== hex(id)) {
            return {ok: false, reason: "id"}
        }
        const shortLen = sdk.verify.shortLength(headSize)
        return {
            ok: true,
            tracking: {
                trackingId: sdk.verify.trackingId(id),
                shortLen,
                digest: hex(id),
                tail: {
                    suite: 1,
                    commit: hex(c),
                    headSize: headSize.toString(),
                    headRoot: hex(headRoot),
                    headTime: BigInt(a.head_time).toString(),
                    headSig: a.head_sig,
                    vrfProof: a.vrf_proof.toLowerCase(),
                    ...(a.head_log_sig ? {headLogSig: a.head_log_sig} : {}),
                },
            },
        }
    } catch {
        return {ok: false, reason: "input"}
    }
}
