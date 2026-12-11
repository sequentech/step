// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A ballots/v2 log for the audit screen's tests (v43): the voter's ballot is
// received with a real Tracking ID v3 answer, made with the vectors' VRF key
// against head0, a checkpoint of this log, then audited. Every object is
// real: the screen proves the `received` entry it rebuilds from the answer,
// head0's place in the log, and the answer itself, with the real SDK.

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {buildBallotEntryV2} from "../services/vitrine/entryV2"
import type {TTrackingAnswer} from "../services/vitrine/ballotAudit"
import {
    ACCEPTED_AT,
    AUDITED_AT,
    ELECTION_ID,
    EVENT_ID,
    IAuditedScenario,
    KEYS,
    LOG_URLS,
    NOW,
    OTHER_BALLOT_ID,
    policyIdOf,
    policyText,
    TestLog,
    WITNESSES,
} from "./vitrine"

/** The vectors' VRF secret key (spike/vectors-v43.json). */
const VRF_SECRET_HEX = "0643cee9d93b438a2882ec6b92d602fb6477319a5b9ce83bde6db68511dc0246"

const sdk = {verify, pure}

export interface IV2AuditedScenario extends IAuditedScenario {
    /** The ballot ID the answer makes, 64 hex digits. */
    ballotId: string
    trackingId: string
    /** The ballot box's answer, as the public part carries it. */
    answer: TTrackingAnswer
    /** The `received` entry, its index and the log's receipt for it. */
    received: Uint8Array
    receivedIndex: number
    receivedReceipt: string
    head0Size: number
}

export interface IV2Options {
    /** The ballot's hash, hex: the digest the answer is made over. */
    digestHex: string
    /** A head0 the log never had: its root is another tree's. */
    foreignHead0?: boolean
}

/** Two other ballots cast, then head0 (2 entries); the voter's ballot is
 * received, another is cast, and the voter's is audited. */
export const v2AuditedScenario = (o: IV2Options): IV2AuditedScenario => {
    const secret = pure.parseVrfSecretKey(VRF_SECRET_HEX)
    const policy = policyText({
        ballotsV2Vrf: pure.encoding.b64encode(pure.vrfPublicKey(secret)),
    })
    const ballots = new TestLog(KEYS.ballots, KEYS.ballotsTime, LOG_URLS.ballots)
    const cast = (ballotId: string, acceptedAt: number) =>
        buildBallotEntryV2(sdk, {
            eventId: EVENT_ID,
            electionId: ELECTION_ID,
            stage: "cast",
            ballotId,
            acceptedAt,
        })
    ballots.add(cast(OTHER_BALLOT_ID, ACCEPTED_AT - 20))
    ballots.add(cast("0e".repeat(32), ACCEPTED_AT - 10))
    const head0Size = 2
    const headRoot = o.foreignHead0
        ? pure.hashes.sha256("another tree")
        : pure.merkle.treeRoot(ballots.leaves(head0Size))
    const headTime = BigInt(NOW - 100)
    const headText = `${ballots.origin}\n${head0Size}\n${pure.encoding.b64encode(headRoot)}\n`
    const headSig = KEYS.ballotsTime.sign(
        pure.headCosignatureMessage(ballots.origin, BigInt(head0Size), headRoot, headTime)
    )
    const commit = pure.commitV3({
        eventId: EVENT_ID,
        electionId: ELECTION_ID,
        suite: 1,
        digest: pure.encoding.hexDecode(o.digestHex, 32),
        voterKey: new Uint8Array(0),
        headSize: BigInt(head0Size),
        headRoot,
    })
    const proof = pure.vrfProve(secret, commit)
    const id = pure.trackingIdV3(commit, pure.vrfOutput(proof))
    const ballotId = pure.encoding.hexEncode(id)
    const answer: TTrackingAnswer = pure.trackingAnswer({
        suite: 1,
        commit,
        proof,
        headSize: BigInt(head0Size),
        headRoot,
        headTime,
        headSig,
        headLogSig: KEYS.ballots.sign(pure.bytes.utf8(headText)),
    })
    const received = buildBallotEntryV2(
        sdk,
        {
            eventId: EVENT_ID,
            electionId: ELECTION_ID,
            stage: "received",
            ballotId,
            acceptedAt: ACCEPTED_AT,
        },
        {
            suite: 1,
            commit: answer.commit,
            headSize: answer.head_size,
            headRoot: answer.head_root,
            headTime: answer.head_time,
            headSig: answer.head_sig,
            vrfProof: answer.vrf_proof,
            headLogSig: answer.head_log_sig,
        }
    )
    const receivedIndex = ballots.add(received)
    ballots.add(cast("0f".repeat(32), ACCEPTED_AT + 1))
    const entry = buildBallotEntryV2(sdk, {
        eventId: EVENT_ID,
        electionId: ELECTION_ID,
        stage: "audited",
        ballotId,
        acceptedAt: AUDITED_AT,
    })
    const index = ballots.add(entry)
    const size = ballots.entries.length
    return {
        policy,
        policyId: policyIdOf(policy),
        ballots,
        entry,
        index,
        receipt: ballots.receipt(index, size, WITNESSES),
        ballotId,
        trackingId: pure.trackingId(id),
        answer,
        received,
        receivedIndex,
        receivedReceipt: ballots.receipt(receivedIndex, size, WITNESSES),
        head0Size,
    }
}
