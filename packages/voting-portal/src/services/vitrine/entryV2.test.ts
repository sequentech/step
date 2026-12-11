// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {V43, V43_ANSWER, v43Policy} from "../../fixtures/vitrineV43"
import {hexToBytes} from "./auditQr"
import {buildBallotEntryV2, withHeadLogSig} from "./entryV2"
import {ownEntry, receiptExpect} from "./receipt"
import type {IVitrineSdk} from "./sdk"
import {checkTrackingAnswer} from "./trackingV3"

const sdk: IVitrineSdk = {verify, pure}
const hex = pure.encoding.hexEncode
const leaf = (entry: Uint8Array) => hex(pure.hashes.leafHash(entry))

beforeAll(async () => {
    await verify.init()
})

const fields = (stage: "received" | "cast", acceptedAt: number) => ({
    eventId: V43.eventId,
    electionId: V43.electionId,
    stage,
    ballotId: V43.idHex,
    acceptedAt,
})

const tail = () => {
    const check = checkTrackingAnswer(sdk, {
        policy: v43Policy(),
        eventId: V43.eventId,
        electionId: V43.electionId,
        ballotHash: V43.ballotHash,
        voterSigningPk: V43.voterKeyDerB64,
        answer: V43_ANSWER,
        now: V43.receivedAcceptedAt,
    })
    if (!check.ok) throw new Error(check.reason)
    return check.tracking.tail
}

test("builds the vector received entry, 13 fields with head_log_sig", () => {
    const entry = buildBallotEntryV2(sdk, fields("received", V43.receivedAcceptedAt), tail())
    expect(hex(entry)).toBe(V43.receivedEntryHex)
    expect(leaf(entry)).toBe(V43.receivedLeafHex)
    expect(pure.entries.parseEntry(entry).fields).toHaveLength(13)
})

test("builds the vector cast entry, with an empty head_log_sig", () => {
    const entry = buildBallotEntryV2(sdk, fields("cast", V43.castAcceptedAt))
    expect(hex(entry)).toBe(V43.castEntryHex)
    expect(leaf(entry)).toBe(V43.castLeafHex)
})

test("refuses a received entry without the log's signature of head0", () => {
    const {headLogSig: _, ...without} = tail()
    expect(() =>
        buildBallotEntryV2(sdk, fields("received", V43.receivedAcceptedAt), without)
    ).toThrow(/head_log_sig/)
})

test("leaves an entry that already has 13 fields as it is", () => {
    const entry = hexToBytes(V43.receivedEntryHex)
    expect(withHeadLogSig(sdk, entry, undefined)).toBe(entry)
})

test("the receipt expects the received entry byte for byte once accepted_at is known", () => {
    const target = {
        eventId: V43.eventId,
        electionId: V43.electionId,
        stage: "received" as const,
        ballotId: V43.idHex,
        v2: true,
        tail: tail(),
    }
    const expect_ = receiptExpect(sdk, target, V43.receivedAcceptedAt)
    expect("entry" in expect_ && hex(expect_.entry)).toBe(V43.receivedEntryHex)
    expect(hex(ownEntry(sdk, target, V43.receivedAcceptedAt)!)).toBe(V43.receivedEntryHex)
})
