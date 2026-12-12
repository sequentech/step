// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {V43, V43_ANSWER, v43Policy} from "../../fixtures/vitrineV43"
import {hexToBytes} from "./auditQr"
import type {IVitrineSdk} from "./sdk"
import {
    checkTrackingAnswer,
    checkTrackingWithoutKey,
    ETrackingDecision,
    hasVrfKey,
    proveAnsweredHead,
    trackingDecision,
    voterKeyDer,
} from "./trackingV3"

const sdk: IVitrineSdk = {verify, pure}

beforeAll(async () => {
    await verify.init()
})

const input = {
    eventId: V43.eventId,
    electionId: V43.electionId,
    ballotHash: V43.ballotHash,
    voterSigningPk: V43.voterKeyDerB64,
    answer: V43_ANSWER,
    // The device's clock when the ballot box answered: head0 is fresh then.
    now: V43.receivedAcceptedAt,
}

test("refuses an answer whose head0 is stale at the device's clock", () => {
    expect(
        checkTrackingAnswer(sdk, {...input, policy: v43Policy(), now: V43.headTime + 3600})
    ).toEqual({ok: false, reason: "head-older"})
})

test("checks the vector answer and keeps what the received entry needs", () => {
    const check = checkTrackingAnswer(sdk, {...input, policy: v43Policy()})
    expect(check).toEqual({
        ok: true,
        tracking: {
            trackingId: V43.trackingId,
            shortLen: 8,
            digest: V43.idHex,
            tail: {
                suite: 1,
                commit: V43.commitHex,
                headSize: "1234",
                headRoot: V43.headRootHex,
                headTime: V43_ANSWER.head_time,
                headSig: V43_ANSWER.head_sig,
                headLogSig: V43_ANSWER.head_log_sig,
                vrfProof: V43.proofHex,
            },
        },
    })
})

test("takes the voter's key raw as well as DER", () => {
    const der = voterKeyDer(V43.voterKeyDerB64)
    const raw = btoa(String.fromCharCode(...Array.from(der.slice(-32))))
    expect(voterKeyDer(raw)).toEqual(der)
    expect(checkTrackingAnswer(sdk, {...input, voterSigningPk: raw, policy: v43Policy()}).ok).toBe(
        true
    )
})

test.each([
    ["a proof for something else", {vrf_proof: `${V43.proofHex.slice(0, -2)}00`}, "proof"],
    ["another Tracking ID", {tracking_id: V43_ANSWER.tracking_id.replace(/^D/, "E")}, "id"],
    ["another commitment", {commit: "00".repeat(32)}, "id"],
    ["a head the log never signed", {head_size: "1235"}, "head-sig"],
])("refuses %s", (_, change, reason) => {
    const check = checkTrackingAnswer(sdk, {
        ...input,
        answer: {...V43_ANSWER, ...change},
        policy: v43Policy(),
    })
    expect(check).toEqual({ok: false, reason})
})

test("refuses a head older than the one this device sent", () => {
    const check = checkTrackingAnswer(sdk, {
        ...input,
        policy: v43Policy(),
        sentHead: {
            origin: V43.origin,
            size: V43.headSize + BigInt(1),
            root: hexToBytes(V43.headRootHex),
        } as never,
    })
    expect(check).toEqual({ok: false, reason: "head-older"})
})

test("refuses another ballot's hash or a malformed key", () => {
    expect(
        checkTrackingAnswer(sdk, {...input, ballotHash: "11".repeat(32), policy: v43Policy()})
    ).toEqual({ok: false, reason: "proof"})
    expect(
        checkTrackingAnswer(sdk, {...input, voterSigningPk: "AAAA", policy: v43Policy()})
    ).toEqual({ok: false, reason: "input"})
})

test("needs the policy's VRF key for the full check", () => {
    expect(hasVrfKey(v43Policy())).toBe(true)
    expect(hasVrfKey(v43Policy(false))).toBe(false)
    expect(checkTrackingAnswer(sdk, {...input, policy: v43Policy(false)})).toEqual({
        ok: false,
        reason: "no-vrf-key",
    })
})

test("without a pinned key, still ties the code to this ballot", () => {
    const check = checkTrackingWithoutKey(sdk, input)
    expect(check.ok && check.tracking.trackingId).toBe(V43.trackingId)
    expect(checkTrackingWithoutKey(sdk, {...input, ballotHash: "11".repeat(32)})).toEqual({
        ok: false,
        reason: "id",
    })
    expect(
        checkTrackingWithoutKey(sdk, {
            ...input,
            answer: {...V43_ANSWER, vrf_proof: `${V43.proofHex.slice(0, -2)}00`},
        })
    ).toEqual({ok: false, reason: "id"})
})

describe("trackingDecision fails closed", () => {
    const keyed = v43Policy()
    const plain = v43Policy(false)
    it.each([
        ["transparency on, no pinned policy, an answer", true, undefined, true, "unpinned"],
        ["transparency on, no pinned policy, no answer", true, undefined, false, "unpinned"],
        ["a VRF key and no answer", true, keyed, false, "missing"],
        ["a v3 answer under a policy without a VRF key", true, plain, true, "no-vrf-key"],
    ])("shows no code: %s", (_, transparencyOn, policy, hasAnswer, reason) => {
        expect(trackingDecision({transparencyOn, policy, hasAnswer})).toEqual({
            kind: ETrackingDecision.PROBLEM,
            reason,
        })
    })
    it.each([
        ["a VRF key and an answer", true, keyed, true, ETrackingDecision.CHECK],
        ["a plain v1 policy and no answer", true, plain, false, ETrackingDecision.LEGACY],
        ["transparency off and no answer", false, undefined, false, ETrackingDecision.LEGACY],
        [
            "transparency off and an answer",
            false,
            undefined,
            true,
            ETrackingDecision.CHECK_WITHOUT_KEY,
        ],
    ])("%s", (_, transparencyOn, policy, hasAnswer, kind) => {
        expect(trackingDecision({transparencyOn, policy, hasAnswer})).toEqual({kind})
    })
})

describe("proveAnsweredHead: the box's head0 must extend the one sent", () => {
    const verified = () => {
        const check = checkTrackingAnswer(sdk, {...input, policy: v43Policy()})
        if (!check.ok) throw new Error(check.reason)
        return check.tracking
    }
    const withUrl = () => {
        const policy = v43Policy()
        const log = policy.logs.get("ballots") as unknown as {url?: string}
        log.url = "https://log.example/ballots/"
        return policy
    }
    const answer = (status: number, body: string) =>
        ({
            ok: status >= 200 && status < 300,
            status,
            arrayBuffer: async () => new TextEncoder().encode(body).buffer,
        }) as never
    const sent = (size: bigint, rootHex: string) =>
        ({origin: V43.origin, size, root: hexToBytes(rootHex)}) as never

    test("the same head needs no proof", async () => {
        const fetch = jest.fn()
        const tracking = verified()
        await expect(
            proveAnsweredHead(sdk, {
                policy: v43Policy(),
                sentHead: sent(V43.headSize, V43.headRootHex),
                tracking,
                fetch: fetch as never,
            })
        ).resolves.toEqual({ok: true, tracking})
        expect(fetch).not.toHaveBeenCalled()
    })

    test("another root at the same size is a split", async () => {
        await expect(
            proveAnsweredHead(sdk, {
                policy: v43Policy(),
                sentHead: sent(V43.headSize, "11".repeat(32)),
                tracking: verified(),
            })
        ).resolves.toEqual({ok: false, reason: "head-split"})
    })

    test("a larger head is asked of the log; no proof, no code", async () => {
        const fetch = jest.fn(async (_url: string) => answer(404, ""))
        await expect(
            proveAnsweredHead(sdk, {
                policy: withUrl(),
                sentHead: sent(BigInt(1000), "22".repeat(32)),
                tracking: verified(),
                fetch: fetch as never,
            })
        ).resolves.toEqual({ok: false, reason: "head-unproven"})
        expect(fetch.mock.calls[0]?.[0]).toBe(
            "https://log.example/ballots/proof/consistency/1000/1234"
        )
    })

    test("a proof that doesn't connect the heads is a split", async () => {
        const fetch = jest.fn(async () => answer(200, `${btoa("x".repeat(32))}\n`))
        await expect(
            proveAnsweredHead(sdk, {
                policy: withUrl(),
                sentHead: sent(BigInt(1000), "22".repeat(32)),
                tracking: verified(),
                fetch: fetch as never,
            })
        ).resolves.toEqual({ok: false, reason: "head-split"})
    })
})
