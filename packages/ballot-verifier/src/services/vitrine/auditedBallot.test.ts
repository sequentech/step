// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import * as verify from "@vitrine/verify"
import type {BallotMatch, Policy} from "@vitrine/verify"
import * as pure from "@vitrine/verify/pure"
import {
    auditedScenario,
    AUDITED_AT,
    BALLOT_ID,
    ballotEntry,
    bucketAnswer,
    bucketUrlOf,
    ELECTION_ID,
    EVENT_ID,
    FakeNet,
    KEYS,
    LOG_SERVER,
    LOG_URLS,
    MONITOR_URL,
    OTHER_BALLOT_ID,
    OTHER_ELECTION_ID,
    OTHER_TRACKING_ID,
    policyText,
    TestLog,
    TRACKING_ID,
} from "../../fixtures/vitrine"
import {
    auditedFromPayload,
    auditedReference,
    ballotStage,
    bucketServers,
    EEntriesKind,
    ELocateKind,
    EPolicyProblem,
    EStageKind,
    findBallotEntries,
    hubIdentity,
    loadAuditedPolicy,
    locateBallot,
    publicConfigUrl,
    receivedReference,
} from "./auditedBallot"
import {V43, V43_ANSWER} from "../../fixtures/vitrineV43"
import {examinePolicy, PINNED_POLICIES_KEY} from "./policies"
import type {IVitrineSdk} from "./sdk"

const sdk: IVitrineSdk = {verify, pure}
const TENANT_ID = "7c1e5d0a-2b3f-4c4d-8e5f-6a7b8c9d0e1f"
const IDS = {tenantId: TENANT_ID, eventId: EVENT_ID, electionId: ELECTION_ID}
const BUCKET = "https://s3.test/public/"
const GRAPHQL = "https://hasura.test/v1/graphql"
const POLICY_ID = `sha256:${"ab".repeat(32)}`
const CHARS = TRACKING_ID.replace(/-/g, "")

let net: FakeNet

beforeAll(async () => {
    await verify.init()
})

beforeEach(() => {
    localStorage.clear()
    net = new FakeNet()
})

const policyOf = (text: string): Policy => {
    const examined = examinePolicy(sdk, text)
    if (!examined.ok) throw new Error("the test policy doesn't parse")
    return examined.view.policy
}

const config = (policy: string, ids = IDS) =>
    JSON.stringify({
        tenant_id: ids.tenantId,
        election_event_id: ids.eventId,
        election_event_presentation: {vitrine: {policy}},
    })

describe("auditedFromPayload", () => {
    it("reads the election, the policy ID, the ballot ID and the seed from the code", () => {
        const ballotId = new Uint8Array(32).fill(1)
        const seed = new Uint8Array(32).fill(2)
        const policyHash = new Uint8Array(32).fill(0xab)
        expect(auditedFromPayload({...IDS, ballotId, seed, policyHash})).toEqual({
            ids: IDS,
            link: {policyId: POLICY_ID, ballotId, seed},
        })
    })
})

describe("loadAuditedPolicy", () => {
    it("takes the event's policy from its public config when it has the link's ID", async () => {
        const s = auditedScenario()
        net.serve(publicConfigUrl(BUCKET, IDS), config(s.policy))
        const loaded = await loadAuditedPolicy(sdk, BUCKET, IDS, s.policyId, {fetch: net.fetch})
        expect(loaded.ok && loaded.view.policy.id).toBe(s.policyId)
        expect(net.calls).toHaveLength(1)
        expect(net.calls[0].init).toMatchObject({credentials: "omit", redirect: "error"})
    })

    it("takes a pinned policy without asking", async () => {
        const s = auditedScenario()
        localStorage.setItem(PINNED_POLICIES_KEY, JSON.stringify([s.policy]))
        const loaded = await loadAuditedPolicy(sdk, BUCKET, IDS, s.policyId, {fetch: net.fetch})
        expect(loaded.ok).toBe(true)
        expect(net.calls).toEqual([])
    })

    it("refuses a policy with another ID than the link's", async () => {
        const s = auditedScenario()
        net.serve(publicConfigUrl(BUCKET, IDS), config(s.policy))
        expect(await loadAuditedPolicy(sdk, BUCKET, IDS, POLICY_ID, {fetch: net.fetch})).toEqual({
            ok: false,
            problem: EPolicyProblem.UNAVAILABLE,
        })
    })

    it("refuses another event's config", async () => {
        const s = auditedScenario()
        net.serve(
            publicConfigUrl(BUCKET, IDS),
            config(s.policy, {...IDS, eventId: "another-event"})
        )
        expect(await loadAuditedPolicy(sdk, BUCKET, IDS, s.policyId, {fetch: net.fetch})).toEqual({
            ok: false,
            problem: EPolicyProblem.UNAVAILABLE,
        })
    })

    it("says so when the config can't be had", async () => {
        expect(await loadAuditedPolicy(sdk, BUCKET, IDS, POLICY_ID, {fetch: net.fetch})).toEqual({
            ok: false,
            problem: EPolicyProblem.UNAVAILABLE,
        })
    })

    it("refuses a policy that doesn't cover the link's election", async () => {
        const policy = policyText({electionIds: [OTHER_ELECTION_ID]})
        const s = {policy, policyId: policyOf(policy).id}
        net.serve(publicConfigUrl(BUCKET, IDS), config(s.policy))
        expect(await loadAuditedPolicy(sdk, BUCKET, IDS, s.policyId, {fetch: net.fetch})).toEqual({
            ok: false,
            problem: EPolicyProblem.OTHER_ELECTION,
        })
    })
})

describe("hubIdentity", () => {
    const policy = () => policyOf(policyText())

    it("names the hub the settings name, with its operator from the policy", () => {
        expect(hubIdentity(policy(), "h1", "https://any.example/")).toEqual({
            name: "h1",
            operator: "hubco1",
        })
        // A name the policy doesn't have is still the settings' name.
        expect(hubIdentity(policy(), "hub-b", "https://any.example/")).toEqual({name: "hub-b"})
        expect(hubIdentity(undefined, "hub-b", "https://any.example/")).toEqual({name: "hub-b"})
    })

    it("finds the hub whose ballot verifier this page is under", () => {
        const hubs = new Map([
            ["h1", {name: "h1", operator: "hubco1", ballotVerifier: "https://hub1.example/v"}],
            ["h2", {name: "h2", operator: "hubco2", ballotVerifier: "https://hub2.example/v/"}],
        ])
        const withVerifiers = {hubs} as unknown as Policy
        expect(
            hubIdentity(withVerifiers, undefined, "https://hub2.example/v/tenant/t#id=x")
        ).toEqual({name: "h2", operator: "hubco2"})
        // Not a page under it: another path that only starts the same.
        expect(hubIdentity(withVerifiers, undefined, "https://hub1.example/very/")).toEqual({})
    })

    it("names no hub when neither says", () => {
        expect(hubIdentity(policy(), undefined, "https://hub1.example/")).toEqual({})
        expect(hubIdentity(policy(), "  ", "https://hub1.example/")).toEqual({})
    })
})

describe("findBallotEntries", () => {
    const servers = () => bucketServers(policyOf(auditedScenario().policy))

    it("asks the log's own server first, then the monitors", () => {
        expect(servers()).toEqual([
            {server: LOG_SERVER, log: "e/ballots"},
            {server: MONITOR_URL, log: "logs.acme.example/e/ballots"},
            {server: "https://monitor2.example/", log: "logs.acme.example/e/ballots"},
        ])
    })

    it("keeps the ballot whose whole Tracking ID is the link's", async () => {
        const s = auditedScenario()
        net.serve(bucketUrlOf(), bucketAnswer(s.ballots))
        const found = await findBallotEntries(sdk, policyOf(s.policy), TRACKING_ID, IDS, {
            fetch: net.fetch,
        })
        expect(found.kind).toBe(EEntriesKind.FOUND)
        if (found.kind !== EEntriesKind.FOUND) return
        expect(found.match.ballotId).toBe(BALLOT_ID)
        expect(found.match.entries.map((e) => e.stage)).toEqual(["received", "audited"])
        // Only the bucket is asked for: 3 characters of the Tracking ID.
        expect(net.requests()).toEqual([`GET ${bucketUrlOf()}`])
    })

    it("finds nothing when the bucket doesn't list it, or lists it for another election", async () => {
        const s = auditedScenario()
        const policy = policyOf(s.policy)
        const others = new TestLog(KEYS.ballots, KEYS.ballotsTime, LOG_URLS.ballots)
        others.add(ballotEntry(OTHER_BALLOT_ID))
        net.serve(bucketUrlOf(), bucketAnswer(others))
        expect(
            (await findBallotEntries(sdk, policy, TRACKING_ID, IDS, {fetch: net.fetch})).kind
        ).toBe(EEntriesKind.NONE)
        net.serve(bucketUrlOf(), bucketAnswer(s.ballots))
        const elsewhere = {...IDS, electionId: OTHER_ELECTION_ID}
        expect(
            (await findBallotEntries(sdk, policy, TRACKING_ID, elsewhere, {fetch: net.fetch})).kind
        ).toBe(EEntriesKind.NONE)
    })

    it("asks a monitor when the log's server doesn't list buckets", async () => {
        const s = auditedScenario()
        net.serve(
            bucketUrlOf(MONITOR_URL.replace(/\/$/, ""), "logs.acme.example/e/ballots"),
            bucketAnswer(s.ballots)
        )
        const found = await findBallotEntries(sdk, policyOf(s.policy), TRACKING_ID, IDS, {
            fetch: net.fetch,
        })
        expect(found.kind).toBe(EEntriesKind.FOUND)
        expect(net.calls).toHaveLength(2)
    })

    it("asks the next server when one stopped at its limit", async () => {
        const s = auditedScenario()
        net.serve(bucketUrlOf(), JSON.stringify({entries: [], truncated: true}))
        net.serve(
            bucketUrlOf(MONITOR_URL.replace(/\/$/, ""), "logs.acme.example/e/ballots"),
            bucketAnswer(s.ballots)
        )
        const found = await findBallotEntries(sdk, policyOf(s.policy), TRACKING_ID, IDS, {
            fetch: net.fetch,
        })
        expect(found.kind).toBe(EEntriesKind.FOUND)
    })

    it("tells servers that don't list buckets from servers that don't answer", async () => {
        const policy = policyOf(auditedScenario().policy)
        expect(
            (await findBallotEntries(sdk, policy, TRACKING_ID, IDS, {fetch: net.fetch})).kind
        ).toBe(EEntriesKind.UNSUPPORTED)
        net.serve(bucketUrlOf(), "busy", 503)
        expect(
            (await findBallotEntries(sdk, policy, TRACKING_ID, IDS, {fetch: net.fetch})).kind
        ).toBe(EEntriesKind.UNAVAILABLE)
    })
})

describe("ballotStage", () => {
    const match = (...stages: string[]): BallotMatch =>
        ({
            ballotId: BALLOT_ID,
            trackingId: TRACKING_ID,
            shared: 13,
            exact: true,
            event: EVENT_ID,
            election: ELECTION_ID,
            entries: stages.map((stage, index) => ({index, stage, acceptedAt: AUDITED_AT + index})),
        }) as BallotMatch

    it("takes the last audit of a ballot that was never cast, and its receipt before it", () => {
        expect(ballotStage(match("received", "audited", "audited"))).toEqual({
            kind: EStageKind.AUDITED,
            entry: {index: 2, stage: "audited", acceptedAt: AUDITED_AT + 2},
            received: {index: 0, stage: "received", acceptedAt: AUDITED_AT},
        })
        // A `received` entry after the audit is not the one it was made in.
        expect(ballotStage(match("audited", "received"))).toEqual({
            kind: EStageKind.AUDITED,
            entry: {index: 0, stage: "audited", acceptedAt: AUDITED_AT},
        })
    })

    it("never takes a cast ballot as audited", () => {
        expect(ballotStage(match("received", "audited", "cast")).kind).toBe(EStageKind.CAST)
        expect(ballotStage(match("received")).kind).toBe(EStageKind.PENDING)
    })

    it("rebuilds the audited entry the log holds", () => {
        const s = auditedScenario()
        const policy = policyOf(s.policy)
        const view = {policy} as Parameters<typeof auditedReference>[1]
        const ref = auditedReference(
            sdk,
            view,
            match("received", "audited"),
            {index: s.index, stage: "audited", acceptedAt: AUDITED_AT},
            "https://hub.example/v/tenant/t"
        )
        expect(ref.index).toBe(BigInt(s.index))
        expect(Array.from(ref.entry)).toEqual(Array.from(s.entry))
        expect(ref.log).toBe("ballots")
    })

    it("rebuilds a ballots/v2 audited entry when the policy's log writes them", () => {
        const policy = {
            id: POLICY_ID,
            logs: new Map([["ballots", {profiles: [{tag: verify.ELECTION_TAG_V2}]}]]),
        } as unknown as Policy
        const view = {policy} as Parameters<typeof auditedReference>[1]
        const m = match("received", "audited")
        const ref = auditedReference(
            sdk,
            view,
            m,
            {index: 7, stage: "audited", acceptedAt: AUDITED_AT},
            "https://hub.example/v/"
        )
        // The SDK's fields, and an empty 13th field, head_log_sig.
        const built = pure.entries.parseEntry(ref.entry)
        const sdkFields = pure.entries.parseEntry(
            verify.buildElectionEntryV2({
                eventId: m.event,
                electionId: m.election,
                stage: "audited",
                ballotId: m.ballotId,
                acceptedAt: AUDITED_AT,
            })
        ).fields
        expect(built.fields).toHaveLength(13)
        expect(built.fields.slice(0, sdkFields.length)).toEqual(sdkFields)
        expect(built.fields[12]?.value).toHaveLength(0)
        expect(ref.entry).not.toEqual(
            pure.entries.buildElectionEntry({
                eventId: m.event,
                electionId: m.election,
                stage: "audited",
                ballotId: m.ballotId,
                acceptedAt: AUDITED_AT,
            })
        )
    })
})

describe("receivedReference", () => {
    const v2View = {
        policy: {
            id: POLICY_ID,
            logs: new Map([["ballots", {profiles: [{tag: verify.ELECTION_TAG_V2}]}]]),
        },
    } as unknown as Parameters<typeof receivedReference>[1]
    const vectorMatch = {
        ballotId: V43.idHex,
        trackingId: V43.trackingId,
        shared: 13,
        exact: true,
        event: V43.eventId,
        election: V43.electionId,
        entries: [],
    } as unknown as BallotMatch
    const received = {index: 1300, stage: "received" as const, acceptedAt: V43.receivedAcceptedAt}

    it("rebuilds the vector's received entry, all 13 fields, from the tracking answer", () => {
        const ref = receivedReference(sdk, v2View, vectorMatch, received, V43_ANSWER, "https://v/")
        expect(Buffer.from(ref.entry).toString("hex")).toBe(V43.receivedEntryHex)
        expect(Buffer.from(pure.hashes.leafHash(ref.entry)).toString("hex")).toBe(
            V43.receivedLeafHex
        )
        expect(ref.index).toBe(BigInt(1300))
    })

    it("makes another entry from an answer with any field changed", () => {
        const changed = [
            {commit: "00".repeat(32)},
            {head_size: "1233"},
            {head_root: "00".repeat(32)},
            {head_time: "1793001699"},
            {head_log_sig: Buffer.alloc(64).toString("base64")},
        ]
        for (const change of changed) {
            const ref = receivedReference(
                sdk,
                v2View,
                vectorMatch,
                received,
                {...V43_ANSWER, ...change},
                "https://v/"
            )
            expect(Buffer.from(ref.entry).toString("hex")).not.toBe(V43.receivedEntryHex)
        }
        const noSig: Partial<typeof V43_ANSWER> = {...V43_ANSWER}
        delete noSig.head_log_sig
        expect(() =>
            receivedReference(sdk, v2View, vectorMatch, received, noSig as never, "https://v/")
        ).toThrow()
    })
})

describe("locateBallot", () => {
    const answer = (located: unknown) => JSON.stringify({data: {locate_ballot: located}})
    const locate = () => locateBallot(GRAPHQL, IDS, TRACKING_ID, {fetch: net.fetch})

    it("asks for the whole Tracking ID, with no credentials", async () => {
        net.serve(
            GRAPHQL,
            answer({status: "found", ballot_id: TRACKING_ID, public_part: {version: 1}}),
            200,
            "POST"
        )
        expect(await locate()).toEqual({kind: ELocateKind.FOUND, publicPart: {version: 1}})
        const [call] = net.calls
        expect(call.init).toMatchObject({method: "POST", credentials: "omit"})
        expect(JSON.parse(String(call.init?.body)).variables).toEqual({
            electionEventId: EVENT_ID,
            electionId: ELECTION_ID,
            ballotId: CHARS,
        })
    })

    it("takes no other ballot's record", async () => {
        net.serve(
            GRAPHQL,
            answer({status: "found", ballot_id: OTHER_TRACKING_ID, public_part: {version: 1}}),
            200,
            "POST"
        )
        expect((await locate()).kind).toBe(ELocateKind.NOT_FOUND)
        net.serve(GRAPHQL, answer({status: "not-found"}), 200, "POST")
        expect((await locate()).kind).toBe(ELocateKind.NOT_FOUND)
        // A cast ballot's content is never taken for an audited one.
        net.serve(
            GRAPHQL,
            answer({status: "found", ballot_id: TRACKING_ID, content: "{}", public_part: null}),
            200,
            "POST"
        )
        expect((await locate()).kind).toBe(ELocateKind.NOT_FOUND)
    })

    it("says so when the locator doesn't answer, or refuses", async () => {
        net.serve(GRAPHQL, "", 500, "POST")
        expect((await locate()).kind).toBe(ELocateKind.UNAVAILABLE)
        net.serve(GRAPHQL, JSON.stringify({errors: [{message: "no"}]}), 200, "POST")
        expect((await locate()).kind).toBe(ELocateKind.UNAVAILABLE)
    })
})
