// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// head0 against the checkpoint that proves a ballot's `received` entry: a
// real log, its real consistency proofs, the SDK's proof check.

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {
    ballotEntry,
    chainText,
    FakeNet,
    KEYS,
    LOG_URLS,
    OTHER_BALLOT_ID,
    policyText,
    TestLog,
    WITNESSES,
} from "../../fixtures/vitrine"
import {EHead0Proof, provePinnedHeadExtends, provenCheckpoint} from "./head0Proof"
import {examinePolicy, IPolicyView} from "./policies"
import type {IVitrineSdk} from "./sdk"

const sdk: IVitrineSdk = {verify, pure}

beforeAll(async () => {
    await verify.init()
})

const log = () => {
    const l = new TestLog(KEYS.ballots, KEYS.ballotsNote, LOG_URLS.ballots)
    for (let i = 0; i < 7; i++)
        l.add(ballotEntry(i % 2 ? OTHER_BALLOT_ID : undefined, undefined, 1000 + i))
    return l
}

const view = (): IPolicyView => {
    const examined = examinePolicy(sdk, policyText())
    if (!examined.ok) throw new Error("not a valid policy")
    return examined.view
}

const headOf = (l: TestLog, size: number) => ({
    size: BigInt(size),
    root: pure.merkle.treeRoot(l.leaves(size)),
})

describe("provenCheckpoint", () => {
    it("reads the checkpoint of the chain's receipt", () => {
        const l = log()
        const chain = chainText("sha256:00", "ballots", {
            issued: pure.bytes.utf8(l.receipt(3, 7, WITNESSES)),
        })
        const cp = provenCheckpoint(sdk, chain)
        expect(cp?.size).toBe(BigInt(7))
        expect(cp?.root).toEqual(headOf(l, 7).root)
        expect(provenCheckpoint(sdk, "not a chain")).toBeUndefined()
    })
})

describe("provePinnedHeadExtends", () => {
    const run = (head: {size: bigint; root: Uint8Array}, net: FakeNet, l = log()) =>
        provePinnedHeadExtends(
            sdk,
            view(),
            head,
            pure.checkpoints.parseCheckpointText(l.checkpointText(7)),
            {fetch: net.fetch}
        )
    const consistencyUrl = (from: number) => `${LOG_URLS.ballots}proof/consistency/${from}/7`

    it("proves a head0 of the log by the log's consistency proof", async () => {
        const l = log()
        const net = new FakeNet()
        net.serve(consistencyUrl(3), l.consistency(3, 7))
        expect(await run(headOf(l, 3), net, l)).toBe(EHead0Proof.EXTENDS)
        expect(net.requests()).toEqual([`GET ${consistencyUrl(3)}`])
    })

    it("fails a head0 the log never had", async () => {
        const l = log()
        const net = new FakeNet()
        net.serve(consistencyUrl(3), l.consistency(3, 7))
        const foreign = {size: BigInt(3), root: pure.hashes.sha256("another tree")}
        expect(await run(foreign, net, l)).toBe(EHead0Proof.FAILED)
        // At the checkpoint's own size, the roots must be equal.
        expect(await run({size: BigInt(7), root: foreign.root}, net, l)).toBe(EHead0Proof.FAILED)
        expect(await run(headOf(l, 7), net, l)).toBe(EHead0Proof.EXTENDS)
        // Past the checkpoint, it can't be the head the entry was made after.
        expect(await run({size: BigInt(8), root: foreign.root}, net, l)).toBe(EHead0Proof.FAILED)
    })

    it("proves nothing when the log doesn't answer", async () => {
        const l = log()
        expect(await run(headOf(l, 3), new FakeNet(), l)).toBe(EHead0Proof.UNAVAILABLE)
    })
})
