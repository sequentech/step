// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Format v2: a `received` ballots/v3 entry's receipt chain keeps head0's
// signed checkpoint note in its `head0` block (receipt-chain/v2), and the
// verifier checks the note against the entry's head fields.

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {BALLOT_ID, EVENT_ID, ELECTION_ID, KEYS, NOW, scenario} from "../../fixtures/vitrine"
import vectors from "../../fixtures/vectorsV3.json"
import {hexToBytes} from "./auditQr"
import {chainDocument, receiptExpect} from "./receipt"
import type {IVitrineSdk} from "./sdk"
import type {ITrackingTail} from "./trackingV3"

const sdk: IVitrineSdk = {verify, pure}
const hex = pure.encoding.hexEncode

beforeAll(async () => {
    await verify.init()
})

const HEAD_TIME = NOW - 40
const ACCEPTED_AT = NOW - 30

/** A ballots log with five cast ballots, head0 at size 5, then the voter's
 * `received` entry committed to it, and the voter's chain for it. */
const received = (head0Note?: (note: string) => string) => {
    const s = scenario()
    const log = s.ballots
    for (let i = 0; i < 5; i++) {
        log.add(
            pure.entries.buildElectionEntry({
                eventId: EVENT_ID,
                electionId: ELECTION_ID,
                stage: "cast",
                ballotId: pure.hashes.sha256(`ballot ${i}`),
                acceptedAt: ACCEPTED_AT - 100 + i,
            })
        )
    }
    const head0 = log.checkpoint(5, [], HEAD_TIME)
    const headRoot = pure.merkle.treeRoot(log.leaves(5))
    const commit = verify.commitV3({
        eventId: EVENT_ID,
        electionId: ELECTION_ID,
        suite: 1,
        digest: pure.hashes.sha256("the ballot"),
        voterKey: new Uint8Array(0),
        headSize: BigInt(5),
        headRoot,
    })
    const proof = verify.vrfProve(hexToBytes(vectors.vrf.secret_key_hex), commit)
    const tail: ITrackingTail = {
        suite: 1,
        commit: hex(commit),
        headSize: "5",
        headRoot: hex(headRoot),
        headTime: String(HEAD_TIME),
        vrfProof: hex(proof),
        headNote: head0Note ? head0Note(head0) : head0,
    }
    const target = {
        eventId: EVENT_ID,
        electionId: ELECTION_ID,
        stage: "received" as const,
        ballotId: BALLOT_ID,
        tail,
    }
    const entry = pure.entries.buildElectionEntry({
        ...target,
        acceptedAt: ACCEPTED_AT,
        tail: {...tail, headSize: BigInt(5)},
    })
    const index = log.add(entry)
    const receipt = log.receipt(index, index + 1, KEYS.witnesses.slice(0, 2), NOW - 10)
    const chain = chainDocument(sdk, s.policyId, {issued: receipt, head0: tail.headNote})
    const policy = pure.policies.parsePolicy(s.policy)
    return {chain, target, policy}
}

test("the chain of a received entry keeps head0's note", () => {
    const {chain, target} = received()
    const parsed = pure.parseChain(chain)
    expect(chain.startsWith("vitrine/receipt-chain/v2\n")).toBe(true)
    expect(pure.bytes.fromUtf8(parsed.head0!)).toBe(target.tail.headNote)
    // head0's note is about 3.4 KB: one ML-DSA-44 line.
    expect(target.tail.headNote.length).toBeGreaterThan(3_000)
    expect(target.tail.headNote.length).toBeLessThan(4_000)
})

test("the verifier checks the head0 block against the entry", () => {
    const {chain, target, policy} = received()
    const result = pure.verifyChain(chain, policy, {
        expect: receiptExpect(sdk, target, ACCEPTED_AT),
        now: NOW,
    })
    const step = result.steps.find((s) => s.code === "entry-head0")
    expect(step?.ok).toBe(true)
    expect(result.tiers.find((t) => t.tier === "record")?.status).not.toMatch(/invalid|failed/)
})

test("a head0 note of another head is damaged data", () => {
    const other = (note: string) => note.replace(/\n5\n/, "\n4\n")
    const {chain, target, policy} = received(other)
    const result = pure.verifyChain(chain, policy, {
        expect: receiptExpect(sdk, {...target}, ACCEPTED_AT),
        now: NOW,
    })
    expect(result.steps.find((s) => s.code === "entry-head0")?.ok).toBe(false)
    expect(result.ok).toBe(false)
})
