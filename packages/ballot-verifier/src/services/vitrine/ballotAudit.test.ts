// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Opening an audited ballot with the code from the voter's device: the
// public part's hash, the ballot box's Tracking ID v3 answer (checked with the
// real SDK on the v43 vectors) and the seed, in that order.

import * as verify from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {QR_VECTOR, V43, V43_ANSWER, v43Policy} from "../../fixtures/vitrineV43"
import {hexToBytes} from "./auditQr"
import {
    asPublicPart,
    EAuditFailure,
    EAuditOutcome,
    IOpenService,
    IPublicPart,
    openAuditedBallot,
    voterKeyDer,
} from "./ballotAudit"
import type {IVitrineSdk} from "./sdk"

const sdk: IVitrineSdk = {verify, pure}

beforeAll(async () => {
    await verify.init()
})

const SELECTIONS = [{contest_id: "mayor", choices: [{id: "ortega", selected: 0}]}]
const STYLE = {id: "style", contests: []}

const part = (extra: Partial<IPublicPart> = {}): IPublicPart => ({
    version: 1,
    suite: 1,
    ballot_hash: V43.ballotHash,
    hashable_ballot: JSON.stringify({contests: ["EQ"], config: "style"}),
    ballot_style: STYLE,
    voter_signing_pk: V43.voterKeyDerB64,
    tracking: V43_ANSWER,
    ...extra,
})

const service = (over: Partial<IOpenService> = {}): IOpenService => ({
    hashHashableBallot: jest.fn(() => V43.ballotHash),
    hashHashableMultiBallot: jest.fn(() => V43.ballotHash),
    openHashableBallotWithSeed: jest.fn(() => ({
        ballot_hash: V43.ballotHash,
        auditable_ballot: {contests: ["opened"]},
        decoded_contests: SELECTIONS,
    })),
    openHashableMultiBallotWithSeed: jest.fn(() => {
        throw new Error("not this one")
    }),
    ...over,
})

// The audit is checked at the time the log proved the ballot was received.
const open = (
    s: IOpenService,
    p: IPublicPart = part(),
    withVrf = true,
    now: number | undefined = V43.receivedAcceptedAt
) =>
    openAuditedBallot(sdk, s, {
        policy: v43Policy(withVrf),
        eventId: V43.eventId,
        electionId: V43.electionId,
        part: p,
        ballotId: hexToBytes(V43.idHex),
        seed: hexToBytes(QR_VECTOR.seedHex),
        ...(now === undefined ? {} : {now}),
    })

describe("openAuditedBallot", () => {
    it("checks head0 as fresh when the ballot was received, not at the device's time", () => {
        expect(open(service()).outcome).toBe(EAuditOutcome.VERIFIED)
        // An hour after head0, at the device's time, it would be stale.
        expect(open(service(), part(), true, V43.headTime + 3600)).toEqual({
            outcome: EAuditOutcome.MISMATCH,
            failure: EAuditFailure.TRACKING,
        })
    })

    it("opens the ballot the code names, with its seed, once every check passes", () => {
        const s = service()
        expect(open(s)).toEqual({
            outcome: EAuditOutcome.VERIFIED,
            selections: SELECTIONS,
            ballotStyle: STYLE,
            opened: {contests: ["opened"]},
        })
        expect(s.openHashableBallotWithSeed).toHaveBeenCalledWith(
            part().hashable_ballot,
            JSON.stringify(STYLE),
            QR_VECTOR.seedHex
        )
    })

    it("uses the multi-contest bindings for a ballot whose contests are one string", () => {
        const s = service({
            openHashableMultiBallotWithSeed: jest.fn(() => ({
                ballot_hash: V43.ballotHash,
                auditable_ballot: {},
                decoded_contests: SELECTIONS,
            })),
        })
        const multi = part({hashable_ballot: JSON.stringify({contests: "EQ", config: "s"})})
        expect(open(s, multi).outcome).toBe(EAuditOutcome.VERIFIED)
        expect(s.hashHashableMultiBallot).toHaveBeenCalled()
        expect(s.hashHashableBallot).not.toHaveBeenCalled()
    })

    it("fails a ballot whose hash isn't the public part's, and never opens it", () => {
        const s = service({hashHashableBallot: jest.fn(() => "00".repeat(32))})
        expect(open(s)).toEqual({outcome: EAuditOutcome.MISMATCH, failure: EAuditFailure.HASH})
        expect(s.openHashableBallotWithSeed).not.toHaveBeenCalled()
    })

    it("fails when the ballot box's answer doesn't verify", () => {
        const s = service()
        const forged = part({
            tracking: {...V43_ANSWER, head_note: V43_ANSWER.head_note.replace("\nlfI/", "\nAfI/")},
        })
        expect(open(s, forged)).toEqual({
            outcome: EAuditOutcome.MISMATCH,
            failure: EAuditFailure.TRACKING,
        })
        expect(s.openHashableBallotWithSeed).not.toHaveBeenCalled()
    })

    it("fails when the answer names another ballot than the code", () => {
        const s = service()
        const result = openAuditedBallot(sdk, s, {
            policy: v43Policy(),
            eventId: V43.eventId,
            electionId: V43.electionId,
            part: part(),
            ballotId: new Uint8Array(32),
            seed: hexToBytes(QR_VECTOR.seedHex),
        })
        expect(result).toEqual({outcome: EAuditOutcome.MISMATCH, failure: EAuditFailure.TRACKING})
    })

    it("fails when the seed doesn't open the ballot", () => {
        const s = service({
            openHashableBallotWithSeed: jest.fn(() => {
                throw new Error("The seed does not open this ballot")
            }),
        })
        expect(open(s)).toEqual({outcome: EAuditOutcome.MISMATCH, failure: EAuditFailure.SEED})
    })

    it("can't check a ballot whose policy has no VRF key, nor one it can't hash", () => {
        expect(open(service(), part(), false)).toEqual({outcome: EAuditOutcome.NOT_VERIFIABLE})
        const broken = service({
            hashHashableBallot: jest.fn(() => {
                throw new Error("bad ballot")
            }),
        })
        jest.spyOn(console, "error").mockImplementation(() => undefined)
        expect(open(broken)).toEqual({outcome: EAuditOutcome.NOT_VERIFIABLE})
    })
})

describe("asPublicPart", () => {
    it("takes a public part, as an object or as text", () => {
        expect(asPublicPart(part())).toEqual(part())
        expect(asPublicPart(JSON.stringify(part()))).toEqual(part())
    })

    it("takes nothing else", () => {
        for (const value of [null, "", "{}", {version: 2}, {...part(), tracking: null}]) {
            expect(asPublicPart(value)).toBeUndefined()
        }
    })
})

describe("voterKeyDer", () => {
    it("keeps a DER key, wraps a raw one, and is empty without one", () => {
        const der = voterKeyDer(V43.voterKeyDerB64)
        expect(der).toHaveLength(44)
        expect(voterKeyDer(btoa(String.fromCharCode(...Array.from(der.slice(12)))))).toEqual(der)
        expect(voterKeyDer(null)).toHaveLength(0)
    })
})
