// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {V43, V43_ANSWER, v43Policy} from "../../fixtures/vitrineV43"
import {buildBallotEntry} from "./entryV3"
import {ownEntry, receiptExpect} from "./receipt"
import type {IVitrineSdk} from "./sdk"
import {checkTrackingAnswer, trackingTail} from "./trackingV3"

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

const tracked = () => {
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

test("builds the vector received entry: 11 fields, no signatures", () => {
    const entry = buildBallotEntry(
        sdk,
        fields("received", V43.receivedAcceptedAt),
        trackingTail(tracked())
    )
    expect(hex(entry)).toBe(V43.receivedEntryHex)
    expect(leaf(entry)).toBe(V43.receivedLeafHex)
    const parsed = pure.entries.parseEntry(entry)
    expect(parsed.tag).toBe("vitrine/election/ballots/v3")
    expect(parsed.fields).toHaveLength(11)
})

test("builds the vector cast entry, with an empty tail", () => {
    const entry = buildBallotEntry(sdk, fields("cast", V43.castAcceptedAt))
    expect(hex(entry)).toBe(V43.castEntryHex)
    expect(leaf(entry)).toBe(V43.castLeafHex)
})

test("refuses a received entry without its tail", () => {
    expect(() => buildBallotEntry(sdk, fields("received", V43.receivedAcceptedAt))).toThrow()
})

test("the receipt expects the received entry byte for byte once accepted_at is known", () => {
    const target = {
        eventId: V43.eventId,
        electionId: V43.electionId,
        stage: "received" as const,
        ballotId: V43.idHex,
        tail: tracked(),
    }
    const expect_ = receiptExpect(sdk, target, V43.receivedAcceptedAt)
    expect("entry" in expect_ && hex(expect_.entry)).toBe(V43.receivedEntryHex)
    expect(hex(ownEntry(sdk, target, V43.receivedAcceptedAt)!)).toBe(V43.receivedEntryHex)
})

test("the tracked tail keeps head0's note with the log's own line", () => {
    const tail = tracked()
    expect(tail.headNote.startsWith(`${V43.origin}\n1234\n`)).toBe(true)
    expect(tail.headNote).toContain(`— ${V43.origin} `)
})
