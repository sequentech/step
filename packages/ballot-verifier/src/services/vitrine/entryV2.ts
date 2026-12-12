// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A `vitrine/election/ballots/v2` entry (v43 plan, section 3.5) with its 13th
// field, `head_log_sig`: the log's own Ed25519 signature over head0's
// checkpoint body, filled for `received` and empty for `cast` and `audited`.
// The field was added after the SDK this verifier vendors: when the SDK builds a
// 12-field entry, the field is appended here; when it builds all 13, the
// entry is taken as it is.

import type {BallotStage} from "@vitrine/verify"
import type {IVitrineSdk} from "./sdk"

/** The number of fields of a ballots/v2 entry before `head_log_sig`. */
const FIELDS_BEFORE_HEAD_LOG_SIG = 12
const HEAD_LOG_SIG_LENGTH = 64

export interface IEntryV2Fields {
    eventId: string
    electionId: string
    stage: BallotStage
    /** 64 lowercase hex digits, or the 32 bytes. */
    ballotId: string | Uint8Array
    acceptedAt: number | bigint
}

/** A `received` entry's own fields, as the SDK's BallotTailV2 takes them,
 * with the log's signature of head0 (base64 or hex, 64 bytes). */
export interface IEntryV2Tail {
    suite: 1
    commit: string | Uint8Array
    headSize: string | bigint | number
    headRoot: string | Uint8Array
    headTime: string | bigint | number
    headSig: string | Uint8Array
    vrfProof: string | Uint8Array
    headLogSig?: string | Uint8Array
}

const decodeSig = (sdk: IVitrineSdk, sig: string | Uint8Array): Uint8Array => {
    if (typeof sig !== "string") return sig
    const s = sig.trim()
    return s.length === HEAD_LOG_SIG_LENGTH * 2 && /^[0-9a-fA-F]+$/.test(s)
        ? sdk.pure.encoding.hexDecode(s.toLowerCase(), HEAD_LOG_SIG_LENGTH)
        : sdk.pure.encoding.b64decode(s, HEAD_LOG_SIG_LENGTH)
}

/** The entry with its `head_log_sig` field: appended when the SDK built only
 * the first 12 fields. A `received` entry needs the signature. Throws when it
 * is missing or not 64 bytes. */
export const withHeadLogSig = (
    sdk: IVitrineSdk,
    entry: Uint8Array,
    headLogSig: string | Uint8Array | undefined
): Uint8Array => {
    const {parseEntry, encodeEntry, FIELD_PUBLIC} = sdk.pure.entries
    const e = parseEntry(entry)
    if (e.tag !== sdk.verify.ELECTION_TAG_V2 || e.fields.length !== FIELDS_BEFORE_HEAD_LOG_SIG) {
        return entry
    }
    const stage = sdk.pure.bytes.fromUtf8(e.fields[2]!.value)
    let value: Uint8Array = new Uint8Array(0)
    if (stage === "received") {
        if (!headLogSig) throw new TypeError("a received entry needs head_log_sig")
        value = decodeSig(sdk, headLogSig)
        if (value.length !== HEAD_LOG_SIG_LENGTH)
            throw new TypeError("head_log_sig is not 64 bytes")
    }
    return encodeEntry(e.tag, [...e.fields, {kind: FIELD_PUBLIC, value}])
}

/** Builds the ballot's ballots/v2 entry: the tail only for `received`. */
export const buildBallotEntryV2 = (
    sdk: IVitrineSdk,
    f: IEntryV2Fields,
    tail?: IEntryV2Tail
): Uint8Array => {
    const received = f.stage === "received"
    if (received && tail && !tail.headLogSig) {
        throw new TypeError("a received entry needs head_log_sig")
    }
    // The SDK's tail type has headLogSig from fcf2292 on; one without it
    // throws there, and is completed below by an older SDK.
    const entry = sdk.verify.buildElectionEntryV2({
        ...f,
        ...(received && tail ? {tail} : {}),
    } as Parameters<IVitrineSdk["verify"]["buildElectionEntryV2"]>[0])
    return withHeadLogSig(sdk, entry, received ? tail?.headLogSig : undefined)
}
