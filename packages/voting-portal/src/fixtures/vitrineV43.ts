// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The Tracking ID v3 vectors under Vitrine format v2 (vectorsV3.json, a copy
// of Vitrine's packages/verify/test/fixtures/vectors-v3.json at fb1ece7): the
// VRF half (c, the proof, r, the ID) is the v43 vectors'; head0 is now a
// checkpoint note with the log's own dated ML-DSA-44 (0x06) line, and the
// entries are ballots/v3. The audit QR vector (spike/vectors-qr.json) is
// unchanged: its payload holds the ID, which didn't change.

import type {BallotTrackingV3, Policy} from "@vitrine/verify"
import {notes} from "@vitrine/verify/pure"
import {hexToBytes} from "../services/vitrine/auditQr"
import vectors from "./vectorsV3.json"

export const V43 = {
    eventId: vectors.inputs.event_id,
    electionId: vectors.inputs.election_id,
    /** The ballot's hash (suite 1's digest). */
    ballotHash: vectors.inputs.public_digest_hex,
    voterKeyDerB64: vectors.inputs.voter_key_der_b64,
    vrfPublicKeyHex: vectors.vrf.public_key_hex,
    origin: vectors.inputs.origin,
    /** The log's one key: an ML-DSA-44 0x06 vkey named by its origin. */
    logVkey: vectors.inputs.log_vkey,
    headTime: vectors.inputs.head_time,
    /** head0's checkpoint note, with the log's own dated 0x06 line. */
    headNote: vectors.head_note,
    /** The ballots/v3 entries (11 fields) and their leaf hashes. */
    receivedAcceptedAt: 1793001705,
    castAcceptedAt: 1793001710,
    receivedEntryHex: vectors.received_entry_hex,
    receivedLeafHex: vectors.received_leaf_hex,
    castEntryHex: vectors.cast_entry_hex,
    castLeafHex: vectors.cast_leaf_hex,
    headSize: BigInt(vectors.inputs.head_size),
    headRootHex: vectors.inputs.head_root_hex,
    commitHex: vectors.commit_hex,
    proofHex: vectors.proof_hex,
    idHex: vectors.id_hex,
    trackingId: vectors.tracking_id,
    short8: vectors.short_8,
} as const

/** The ballot box's answer for the vector ballot (format v2: `head_note`
 * replaces v43's `head_sig` and `head_log_sig`). */
export const V43_ANSWER: BallotTrackingV3 = {
    suite: 1,
    tracking_id: vectors.tracking_id.replaceAll("-", ""),
    commit: vectors.commit_hex,
    head_size: String(vectors.inputs.head_size),
    head_root: vectors.inputs.head_root_hex,
    head_time: String(vectors.inputs.head_time),
    head_note: vectors.head_note,
    vrf_proof: vectors.proof_hex,
    short_len: 8,
}

/** What `verifyTrackingAnswer` reads of a policy: the ballots log's origin,
 * its 0x06 key and its VRF key. */
export const v43Policy = (withVrf = true): Policy =>
    ({
        id: `sha256:${"08f91679dbb2a83f986f5500149a388b167a45310cd1584458329e5cda36e80c"}`,
        logs: new Map([
            [
                "ballots",
                {
                    name: "ballots",
                    origin: V43.origin,
                    vkey: notes.parseVkey(V43.logVkey),
                    ...(withVrf
                        ? {vrf: {scheme: "bls12-381", key: hexToBytes(V43.vrfPublicKeyHex)}}
                        : {}),
                    profiles: [],
                },
            ],
        ]),
        hubs: new Map(),
    }) as unknown as Policy

export const QR_VECTOR = {
    tenantId: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
    seedHex: "12051bccf79222601e3c9a3998ab5339a4651237d66079461351a1c05310aeb5",
    policyHashHex: "08f91679dbb2a83f986f5500149a388b167a45310cd1584458329e5cda36e80c",
    payloadHex:
        "0190505c8a23a94cdfa26b4e19f6a097d56f1d2c3b4a594e879d102b3c4d5e6f700a1b2c3d4e5f406182738495a6b7c8d96f25e9b07214c1eeb08f611bea1e8d83232657c09e871b54e4f33b12e1b47b9212051bccf79222601e3c9a3998ab5339a4651237d66079461351a1c05310aeb508f91679dbb2a83f986f5500149a388b167a45310cd1584458329e5cda36e80c",
    fragment:
        "v1.AZBQXIojqUzfomtOGfagl9VvHSw7SllOh50QKzxNXm9wChssPU5fQGGCc4SVprfI2W8l6bByFMHusI9hG-oejYMjJlfAnocbVOTzOxLhtHuSEgUbzPeSImAePJo5mKtTOaRlEjfWYHlGE1GhwFMQrrUI-RZ527KoP5hvVQAUmjiLFnpFMQzRWERYMp5c2jboDA",
    url: "http://127.0.0.1:18856/audit#v1.AZBQXIojqUzfomtOGfagl9VvHSw7SllOh50QKzxNXm9wChssPU5fQGGCc4SVprfI2W8l6bByFMHusI9hG-oejYMjJlfAnocbVOTzOxLhtHuSEgUbzPeSImAePJo5mKtTOaRlEjfWYHlGE1GhwFMQrrUI-RZ527KoP5hvVQAUmjiLFnpFMQzRWERYMp5c2jboDA",
} as const
