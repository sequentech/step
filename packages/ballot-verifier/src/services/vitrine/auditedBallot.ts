// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The audit screen of a ballot verifier (design boards HubAudit and
// PhoneHubAudit, v43): it opens an audited ballot from the audit code the
// voting portal's audit screen shows, `<verifier>audit#v1.<base64url>`
// (services/vitrine/auditQr.ts). The code rides in the fragment, so the
// verifier's server never sees it. It names the election, the ballot ID, the
// policy by its hash and the seed that opens the ballot. The rest comes from
// the public record and is checked here: the election's policy must have the
// code's hash; the ballot's entries come from a bucket of the policy's
// ballots log, which names 3 characters of the Tracking ID and nothing more,
// and the audited one is proved in the log like a receipt; and the ballot's
// public part comes from Step's public ballot locator, with no credentials.
// The old route, `.../audited#id=`, now only says to scan the code.

import type {BallotMatch, BallotStageEntry, Policy, ReceiptReference} from "@vitrine/verify"
import {bytesToHex, IAuditPayload} from "./auditQr"
import type {TTrackingAnswer} from "./ballotAudit"
import {buildBallotEntryV2} from "./entryV2"
import {ballotIdChars, groupBallotId} from "./ballotId"
import {FetchLike, fetchJson, sdkFetch} from "./http"
import {examinePolicy, IPolicyView, pinnedPolicies, policyElections} from "./policies"
import type {IVitrineSdk} from "./sdk"

/** The route that opens an audit code, under the app's base. */
export const AUDIT_ROUTE = "/audit"

/** The route of the screen before v43, whose links named a Tracking ID only:
 * it now asks the voter to scan the code on their voting screen. */
export const AUDITED_ROUTE = "/tenant/:tenantId/event/:eventId/election/:electionId/audited"

/** The log whose entries are the ballots'. */
const BALLOTS_LOG = "ballots"

/** What the code names: the ballot, the policy to check it with, and the
 * seed that opens it. */
export interface IAuditedLink {
    /** `sha256:<hex>`. */
    policyId: string
    /** The ballot ID: the Tracking ID's 32 bytes. */
    ballotId: Uint8Array
    /** The seed the voter's device drew for the ballot, 32 bytes. */
    seed: Uint8Array
}

/** Where the ballot is: the route's IDs. */
export interface IAuditedIds {
    tenantId: string
    eventId: string
    electionId: string
}

/** The code's election and link. */
export const auditedFromPayload = (
    payload: IAuditPayload
): {ids: IAuditedIds; link: IAuditedLink} => ({
    ids: {tenantId: payload.tenantId, eventId: payload.eventId, electionId: payload.electionId},
    link: {
        policyId: `sha256:${bytesToHex(payload.policyHash)}`,
        ballotId: payload.ballotId,
        seed: payload.seed,
    },
})

// -- The policy ------------------------------------------------------------------

export enum EPolicyProblem {
    /** Neither this device nor the event's public config has the link's policy. */
    UNAVAILABLE = "unavailable",
    /** The policy is for another event or election than the link's. */
    OTHER_ELECTION = "other-election",
}

export type TPolicyLoad = {ok: true; view: IPolicyView} | {ok: false; problem: EPolicyProblem}

export interface IFetchOptions {
    fetch?: FetchLike
    signal?: AbortSignal
}

/** The URL of an election event's public config in the public bucket. */
export const publicConfigUrl = (publicBucketUrl: string, ids: IAuditedIds): string =>
    `${publicBucketUrl}tenant-${ids.tenantId}/event-${ids.eventId}/election_event_config.json`

const isObject = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

/** The sealed policy text an event's public config carries, in its
 * presentation's Vitrine part, as the voting portal reads it. */
const configPolicy = (config: unknown, ids: IAuditedIds): string | undefined => {
    if (!isObject(config)) return undefined
    if (config.tenant_id !== ids.tenantId || config.election_event_id !== ids.eventId) {
        return undefined
    }
    const presentation = config.election_event_presentation
    const vitrine = isObject(presentation) ? presentation.vitrine : undefined
    const policy = isObject(vitrine) ? vitrine.policy : undefined
    return typeof policy === "string" && policy ? policy : undefined
}

/** Whether the policy's ballots log holds the ballots of the link's election. */
const coversElection = (policy: Policy, ids: IAuditedIds): boolean => {
    const {eventId, electionIds} = policyElections(policy)
    return eventId === ids.eventId && electionIds.includes(ids.electionId)
}

/** The policy the link names: one pinned on this device, else the one the
 * event's public config carries. Either way it is only taken when it is
 * sealed and its ID is the link's, so that neither a config nor a link can
 * pass another policy off; and it must cover the link's election. */
export const loadAuditedPolicy = async (
    sdk: IVitrineSdk,
    publicBucketUrl: string,
    ids: IAuditedIds,
    policyId: string,
    opts: IFetchOptions = {}
): Promise<TPolicyLoad> => {
    let view = pinnedPolicies(sdk).find((pinned) => pinned.policy.id === policyId)
    if (!view) {
        let config: unknown
        try {
            config = await fetchJson(publicConfigUrl(publicBucketUrl, ids), {}, opts)
        } catch (e) {
            if (opts.signal?.aborted) throw e
            return {ok: false, problem: EPolicyProblem.UNAVAILABLE}
        }
        const text = configPolicy(config, ids)
        const examined = text ? examinePolicy(sdk, text) : undefined
        if (examined?.ok && examined.view.policy.id === policyId) view = examined.view
    }
    if (!view) return {ok: false, problem: EPolicyProblem.UNAVAILABLE}
    if (!coversElection(view.policy, ids))
        return {ok: false, problem: EPolicyProblem.OTHER_ELECTION}
    return {ok: true, view}
}

// -- The hub ---------------------------------------------------------------------

/** The hub whose ballot verifier this is, as its header shows it. */
export interface IHubIdentity {
    /** The hub's name in the policy, or what the settings call it. */
    name?: string
    /** Who runs it, from the policy. */
    operator?: string
}

const withSlash = (url: string): string => (url.endsWith("/") ? url : `${url}/`)

/** Which hub this verifier is: the one the settings name, else the one whose
 * `hub-ballot-verifier` URL this page is under. Its operator comes from the
 * policy. Nothing when neither says. */
export const hubIdentity = (
    policy: Policy | undefined,
    configured: string | undefined,
    location: string
): IHubIdentity => {
    const hubs = policy ? Array.from(policy.hubs.values()) : []
    const named = configured?.trim()
    const hub = named
        ? hubs.find((h) => h.name === named)
        : hubs.find((h) => {
              const url = h.ballotVerifier
              return url !== undefined && location.startsWith(withSlash(url))
          })
    const name = named || hub?.name
    return {...(name ? {name} : {}), ...(hub?.operator ? {operator: hub.operator} : {})}
}

// -- The ballot's entries ------------------------------------------------------------

/** A server of the policy that may list a bucket. */
export interface IBucketServer {
    server: string
    log: string
}

/** The log servers and monitors of a policy that may list the buckets of its
 * ballots log, as the voting portal's tracker asks them: the log's own server
 * first, then the monitors in the policy's order. The log's server is the
 * log's URL without the log's path, which is the origin without the domain. */
export const bucketServers = (policy: Policy): IBucketServer[] => {
    const servers: IBucketServer[] = []
    const ballots = policy.logs.get(BALLOTS_LOG)
    if (ballots) {
        const slash = ballots.origin.indexOf("/")
        const name = slash < 0 ? "" : ballots.origin.slice(slash + 1)
        const url = ballots.url?.replace(/\/+$/, "")
        if (name && url?.endsWith(`/${name}`)) {
            servers.push({server: url.slice(0, url.length - name.length - 1), log: name})
        }
        for (const monitor of Array.from(policy.monitors.values())) {
            servers.push({server: monitor.url, log: ballots.origin})
        }
    }
    return servers
}

export enum EEntriesKind {
    /** The bucket lists the ballot. */
    FOUND = "found",
    /** The bucket doesn't list it. */
    NONE = "none",
    /** No server of the policy lists buckets. */
    UNSUPPORTED = "unsupported",
    /** The servers that list them didn't answer. */
    UNAVAILABLE = "unavailable",
}

export type TEntries =
    | {kind: EEntriesKind.FOUND; match: BallotMatch}
    | {kind: EEntriesKind.NONE | EEntriesKind.UNSUPPORTED | EEntriesKind.UNAVAILABLE}

/** The ballot's entries in the policy's ballots log: the servers are asked
 * for the bucket, one after another until one lists it whole, and the ballot
 * whose whole Tracking ID is the link's, in the link's election, is kept. A
 * ballot the bucket doesn't list is not in the record, as far as the servers
 * that answered know. */
export const findBallotEntries = async (
    sdk: IVitrineSdk,
    policy: Policy,
    trackingId: string,
    ids: IAuditedIds,
    opts: IFetchOptions = {}
): Promise<TEntries> => {
    const wanted = ballotIdChars(trackingId)
    let unavailable = false
    let partial = false
    for (const {server, log} of bucketServers(policy)) {
        try {
            const answer = await sdk.verify.lookupTrackingId(server, log, groupBallotId(wanted), {
                fetch: sdkFetch(opts.fetch),
                ...(opts.signal ? {signal: opts.signal} : {}),
            })
            const match = answer.matches.find(
                (m) =>
                    m.exact &&
                    ballotIdChars(m.trackingId) === wanted &&
                    m.event === ids.eventId &&
                    m.election === ids.electionId
            )
            if (match) return {kind: EEntriesKind.FOUND, match}
            // A server that stopped at its limit may have left it out.
            if (!answer.truncated) return {kind: EEntriesKind.NONE}
            partial = true
        } catch (error) {
            if (opts.signal?.aborted) throw error
            if (error instanceof sdk.verify.BucketLookupError && error.status === 404) continue
            unavailable = true
        }
    }
    if (partial) return {kind: EEntriesKind.NONE}
    return {kind: unavailable ? EEntriesKind.UNAVAILABLE : EEntriesKind.UNSUPPORTED}
}

export enum EStageKind {
    /** Its last entry is an audit, and it was never cast. */
    AUDITED = "audited",
    /** It was cast: a cast ballot is never decoded. */
    CAST = "cast",
    /** The ballot box received it, and it is neither cast nor audited yet. */
    PENDING = "pending",
}

export type TStage =
    | {
          kind: EStageKind.AUDITED
          entry: BallotStageEntry
          /** The ballot's `received` entry before the audit, if the log has one. */
          received?: BallotStageEntry
      }
    | {kind: EStageKind.CAST | EStageKind.PENDING}

/** What the ballot's entries say it is. One that was cast is cast, whatever
 * else the log holds for it. An audited one carries its last `received`
 * entry before the audit: the one its Tracking ID v3 was made in. */
export const ballotStage = (match: BallotMatch): TStage => {
    if (match.entries.some((entry) => entry.stage === "cast")) return {kind: EStageKind.CAST}
    const audited = match.entries.filter((entry) => entry.stage === "audited")
    const last = audited[audited.length - 1]
    if (!last) return {kind: EStageKind.PENDING}
    const received = match.entries.filter(
        (entry) => entry.stage === "received" && entry.index < last.index
    )
    const before = received[received.length - 1]
    return {kind: EStageKind.AUDITED, entry: last, ...(before ? {received: before} : {})}
}

/** Whether the policy's ballots log writes ballots/v2 entries. */
export const isBallotsV2 = (sdk: IVitrineSdk, policy: Policy): boolean => {
    const profiles = policy.logs.get(BALLOTS_LOG)?.profiles ?? []
    return profiles[profiles.length - 1]?.tag === sdk.verify.ELECTION_TAG_V2
}

/** The reference of the ballot's `audited` entry, which the log's receipt
 * route serves the proof of, as for a receipt's reference. The entry is the
 * one the bucket listed, rebuilt from its fields: a ballots/v2 one when the
 * policy's log writes them (an `audited` entry has an empty tail). */
export const auditedReference = (
    sdk: IVitrineSdk,
    view: IPolicyView,
    match: BallotMatch,
    entry: BallotStageEntry,
    verifier: string
): ReceiptReference => {
    const fields = {
        eventId: match.event,
        electionId: match.election,
        stage: "audited" as const,
        ballotId: match.ballotId,
        acceptedAt: entry.acceptedAt,
    }
    return {
        verifier,
        policyPrefix: sdk.pure.policyPrefix(view.policy.id),
        log: BALLOTS_LOG,
        index: BigInt(entry.index),
        entry: isBallotsV2(sdk, view.policy)
            ? buildBallotEntryV2(sdk, fields)
            : sdk.pure.entries.buildElectionEntry(fields),
    }
}

/** The reference of the ballot's `received` entry (ballots/v2), rebuilt from
 * the bucket's index and accepted_at and from the public part's tracking
 * answer: commit, head0's size, root, time and signatures, and the VRF proof,
 * with the log's signature of head0. When the log's leaf at that index is
 * this entry, the answer the locator gave is the one the log recorded at
 * receipt, field for field. Throws when the answer can't make an entry. */
export const receivedReference = (
    sdk: IVitrineSdk,
    view: IPolicyView,
    match: BallotMatch,
    received: BallotStageEntry,
    tracking: TTrackingAnswer,
    verifier: string
): ReceiptReference => ({
    verifier,
    policyPrefix: sdk.pure.policyPrefix(view.policy.id),
    log: BALLOTS_LOG,
    index: BigInt(received.index),
    entry: buildBallotEntryV2(
        sdk,
        {
            eventId: match.event,
            electionId: match.election,
            stage: "received",
            ballotId: match.ballotId,
            acceptedAt: received.acceptedAt,
        },
        {
            suite: 1,
            commit: tracking.commit,
            headSize: tracking.head_size,
            headRoot: tracking.head_root,
            headTime: tracking.head_time,
            headSig: tracking.head_sig,
            vrfProof: tracking.vrf_proof,
            ...(tracking.head_log_sig ? {headLogSig: tracking.head_log_sig} : {}),
        }
    ),
})

// -- The ballot ----------------------------------------------------------------------

/** The ballot locator's query: the public record of a ballot, by its whole
 * Tracking ID (the voting portal's queries/LocateBallot.ts). */
const LOCATE_BALLOT = `query LocateBallot($electionEventId: uuid!, $electionId: uuid!, $ballotId: String!) {
    locate_ballot(election_event_id: $electionEventId, election_id: $electionId, ballot_id: $ballotId) {
        status
        ballot_id
        public_part
    }
}`

export enum ELocateKind {
    FOUND = "found",
    NOT_FOUND = "not-found",
    /** The locator didn't answer, or refused. */
    UNAVAILABLE = "unavailable",
}

export type TLocate =
    | {kind: ELocateKind.FOUND; publicPart: unknown}
    | {kind: ELocateKind.NOT_FOUND | ELocateKind.UNAVAILABLE}

/** Asks Step's public ballot locator for the audited ballot's public part,
 * with no credentials; it holds no secret. What it answers is checked
 * against the code before anything is shown. */
export const locateBallot = async (
    graphqlUrl: string,
    ids: IAuditedIds,
    trackingId: string,
    opts: IFetchOptions = {}
): Promise<TLocate> => {
    let answer: unknown
    try {
        answer = await fetchJson(
            graphqlUrl,
            {
                method: "POST",
                headers: {"Content-Type": "application/json"},
                body: JSON.stringify({
                    operationName: "LocateBallot",
                    query: LOCATE_BALLOT,
                    variables: {
                        electionEventId: ids.eventId,
                        electionId: ids.electionId,
                        ballotId: ballotIdChars(trackingId),
                    },
                }),
            },
            opts
        )
    } catch (e) {
        if (opts.signal?.aborted) throw e
        return {kind: ELocateKind.UNAVAILABLE}
    }
    const data = isObject(answer) && isObject(answer.data) ? answer.data : undefined
    const located = data && isObject(data.locate_ballot) ? data.locate_ballot : undefined
    if (!located) return {kind: ELocateKind.UNAVAILABLE}
    if (
        located.status === "found" &&
        located.public_part !== null &&
        located.public_part !== undefined &&
        typeof located.ballot_id === "string" &&
        ballotIdChars(located.ballot_id) === ballotIdChars(trackingId)
    ) {
        return {kind: ELocateKind.FOUND, publicPart: located.public_part}
    }
    return {kind: ELocateKind.NOT_FOUND}
}
