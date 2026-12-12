// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Runs the audit screen's checks (services/vitrine/auditedBallot.ts): the
// code's policy, the ballot's entries in a bucket of the ballots log, then,
// for an audited ballot, the proof of its `audited` entry, asked of the log
// alone, and its public part from the locator, checked against the code and
// opened with the code's seed (services/vitrine/ballotAudit.ts). Nothing is
// shown as the voter's until all of them pass; a cast ballot is never
// fetched, let alone opened.

import {useCallback, useEffect, useRef, useState} from "react"
import type {BallotMatch, BallotStageEntry} from "@vitrine/verify"
import {
    asPublicPart,
    EAuditFailure,
    TTrackingAnswer,
    EAuditOutcome,
    IOpenService,
    openAuditedBallot,
    provideOpenService,
    TAudit,
} from "../../services/vitrine/ballotAudit"
import {bytesToHex, hexToBytes} from "../../services/vitrine/auditQr"
import {
    auditedReference,
    ballotStage,
    EEntriesKind,
    ELocateKind,
    EPolicyProblem,
    EStageKind,
    findBallotEntries,
    hubIdentity,
    IAuditedIds,
    IAuditedLink,
    IHubIdentity,
    loadAuditedPolicy,
    locateBallot,
    receivedReference,
} from "../../services/vitrine/auditedBallot"
import {
    EHead0Proof,
    provePinnedHeadExtends,
    provenCheckpoint,
} from "../../services/vitrine/head0Proof"
import {withHead0} from "../../services/vitrine/entryV3"
import {EStepState, tiersState} from "../../services/vitrine/ballotStatus"
import {
    chainFromReference,
    checkRound,
    ECheckRound,
    expectFromForm,
} from "../../services/vitrine/check"
import type {FetchLike} from "../../services/vitrine/http"
import type {IPolicyView} from "../../services/vitrine/policies"
import {IVitrineSdk, loadVitrineSdk} from "../../services/vitrine/sdk"

/** Where the screen is. */
export enum EAuditedPhase {
    LOADING = "loading",
    /** Not an audit code. */
    BAD_LINK = "bad-link",
    /** An audit code of a later version than this verifier reads. */
    NEWER_CODE = "newer-code",
    /** A link from before v43, which named only the Tracking ID. */
    SCAN_CODE = "scan-code",
    /** The link's policy can't be had: not pinned, and not the event's. */
    NO_POLICY = "no-policy",
    /** The policy is for another election than the link's. */
    OTHER_ELECTION = "other-election",
    /** The public record has no ballot with this Tracking ID. */
    NOT_FOUND = "not-found",
    /** The ballot was cast: it is never decoded. */
    CAST = "cast",
    /** The ballot box received it, and it is neither cast nor audited yet. */
    PENDING = "pending",
    /** The log has the audit, but the locator doesn't have the ballot. */
    NO_CONTENT = "no-content",
    /** The record's servers or the locator didn't answer. */
    UNAVAILABLE = "unavailable",
    /** The log's proof of the audited entry doesn't check out. */
    RECORD_FAILED = "record-failed",
    /** The ballot isn't the one the code names, or the code's seed doesn't
     * open it. */
    MISMATCH = "mismatch",
    /** The ballot couldn't be checked or decoded here. */
    UNCHECKED = "unchecked",
    /** All checks passed: the voter compares. */
    READY = "ready",
}

/** The state of one of the checks the aside lists. */
export enum ECheckState {
    WAITING = "waiting",
    DONE = "done",
    FAILED = "failed",
}

export interface IAuditedChecks {
    record: ECheckState
    secret: ECheckState
    decoded: ECheckState
}

export interface IAuditedBallot {
    phase: EAuditedPhase
    hub: IHubIdentity
    view?: IPolicyView
    /** The full Tracking ID the code names, once the SDK has read it. */
    trackingId?: string
    /** 8, or 12 from about a million ballots. */
    shortLen?: 8 | 12
    /** The ballot's `audited` entry in the log. */
    entry?: BallotStageEntry
    audit?: TAudit
    checks: IAuditedChecks
    retry: () => void
}

export interface IAuditedDeps {
    loadSdk: () => Promise<IVitrineSdk>
    fetch?: FetchLike
    /** The device clock, POSIX seconds. */
    now?: () => number
    openService: () => IOpenService
    /** The page's address, which may say which hub this verifier is. */
    location: () => string
}

export interface IAuditedInput {
    ids: IAuditedIds
    /** What the code names; none for a bad code. */
    link: IAuditedLink | undefined
    /** Why there is no link: the code is not one, is newer, or the page is the
     * old route. */
    noLink?: EAuditedPhase
    publicBucketUrl: string
    graphqlUrl: string
    /** The hub this verifier is, as the settings name it. */
    hubName?: string
}

interface IState {
    phase: EAuditedPhase
    hub: IHubIdentity
    view?: IPolicyView
    trackingId?: string
    shortLen?: 8 | 12
    entry?: BallotStageEntry
    audit?: TAudit
    checks: IAuditedChecks
}

const WAITING: IAuditedChecks = {
    record: ECheckState.WAITING,
    secret: ECheckState.WAITING,
    decoded: ECheckState.WAITING,
}

const DEFAULT_DEPS: IAuditedDeps = {
    loadSdk: loadVitrineSdk,
    openService: provideOpenService,
    location: () => window.location.href,
}

enum ERecordProof {
    DONE = "done",
    FAILED = "failed",
    UNAVAILABLE = "unavailable",
}

/** Whether the ballot's audit is the record's: its entry is proved in the
 * log against a checkpoint the log signed, by the log only. */
const proveAudited = async (
    sdk: IVitrineSdk,
    view: IPolicyView,
    ids: IAuditedIds,
    trackingId: string,
    reference: ReturnType<typeof auditedReference>,
    opts: {fetch?: FetchLike; now?: () => number; signal: AbortSignal}
): Promise<ERecordProof> => {
    const expect = {entry: reference.entry}
    const history = new sdk.verify.PolicyHistory(view.policy)
    try {
        const chain = await chainFromReference(sdk, reference, view, history, opts)
        const {result} = await checkRound(
            sdk,
            {chain, view, expect, history},
            ECheckRound.LOG,
            opts
        )
        const state = tiersState(result, ["record"])
        if (state === EStepState.DONE) return ERecordProof.DONE
        return state === EStepState.FAILED || state === EStepState.DAMAGED
            ? ERecordProof.FAILED
            : ERecordProof.UNAVAILABLE
    } catch (e) {
        if (opts.signal.aborted) throw e
        // The log has no receipt for the entry, is quiet, or didn't answer.
        if (e instanceof sdk.verify.UpgradeError && e.code === "entry-mismatch") {
            return ERecordProof.FAILED
        }
        return ERecordProof.UNAVAILABLE
    }
}

enum EReceivedProof {
    DONE = "done",
    /** The log's `received` entry is not the one the public part's tracking
     * answer makes: the answer is not the one the ballot box gave. */
    MISMATCH = "mismatch",
    /** The proof, or head0's place in the log, doesn't check out. */
    FAILED = "failed",
    UNAVAILABLE = "unavailable",
}

/** Whether the ballot's `received` entry, rebuilt from the public part's
 * tracking answer, is the log's at the bucket's index, proved by the log
 * only; and whether head0, which the entry names, is a checkpoint the log
 * extends: no larger than the entry's index and consistent with the
 * checkpoint that proves the entry. */
const proveReceived = async (
    sdk: IVitrineSdk,
    view: IPolicyView,
    match: BallotMatch,
    received: BallotStageEntry,
    tracking: TTrackingAnswer,
    page: string,
    opts: {fetch?: FetchLike; now?: () => number; signal: AbortSignal}
): Promise<EReceivedProof> => {
    let reference: ReturnType<typeof receivedReference>
    let head0: {size: bigint; root: Uint8Array}
    try {
        reference = receivedReference(sdk, view, match, received, tracking, page)
        head0 = {
            size: BigInt(tracking.head_size),
            root: sdk.pure.encoding.hexDecode(tracking.head_root.toLowerCase(), 32),
        }
    } catch {
        // The answer can't make the entry the log holds.
        return EReceivedProof.MISMATCH
    }
    const history = new sdk.verify.PolicyHistory(view.policy)
    try {
        // head0's signed note rides in the chain (receipt-chain/v2): the
        // check proves it is the entry's pinned head, signed by the log.
        const chain = withHead0(
            sdk,
            await chainFromReference(sdk, reference, view, history, opts),
            tracking.head_note
        )
        const checked = await checkRound(
            sdk,
            {chain, view, expect: {entry: reference.entry}, history},
            ECheckRound.LOG,
            opts
        )
        // A note that is not the entry's pinned head is not the answer the
        // ballot box gave.
        if (checked.result.steps.some((step) => step.code === "entry-head0" && step.ok === false)) {
            return EReceivedProof.MISMATCH
        }
        const state = tiersState(checked.result, ["record"])
        if (state === EStepState.FAILED || state === EStepState.DAMAGED) {
            return EReceivedProof.FAILED
        }
        if (state !== EStepState.DONE) return EReceivedProof.UNAVAILABLE
        const index = checked.result.entry?.index
        if (index !== undefined && index !== received.index) return EReceivedProof.FAILED
        // head0 is a checkpoint from before the entry was appended.
        if (head0.size > BigInt(received.index)) return EReceivedProof.FAILED
        const proven = provenCheckpoint(sdk, checked.chain)
        if (!proven) return EReceivedProof.FAILED
        const extended = await provePinnedHeadExtends(sdk, view, head0, proven, opts)
        if (extended === EHead0Proof.EXTENDS) return EReceivedProof.DONE
        return extended === EHead0Proof.FAILED ? EReceivedProof.FAILED : EReceivedProof.UNAVAILABLE
    } catch (e) {
        if (opts.signal.aborted) throw e
        if (e instanceof sdk.verify.UpgradeError) {
            if (e.code === "entry-mismatch") return EReceivedProof.MISMATCH
            // The log answered that it has no such leaf, where the bucket
            // lists the ballot's `received` entry: the entry the answer makes
            // is not the log's. (No answer at all is not this.)
            if (e.code === "not-found" && /\bHTTP 404\b/.test(e.message)) {
                return EReceivedProof.MISMATCH
            }
        }
        // No answer, or a quiet log: nothing is shown as the voter's.
        return EReceivedProof.UNAVAILABLE
    }
}

export const useAuditedBallot = (
    input: IAuditedInput,
    deps: Partial<IAuditedDeps> = {}
): IAuditedBallot => {
    const [state, setState] = useState<IState>({
        phase: EAuditedPhase.LOADING,
        hub: input.hubName ? {name: input.hubName} : {},
        checks: WAITING,
    })
    const depsRef = useRef<IAuditedDeps>({...DEFAULT_DEPS, ...deps})
    depsRef.current = {...DEFAULT_DEPS, ...deps}
    const [attempt, setAttempt] = useState(0)
    const {ids, link, noLink, publicBucketUrl, graphqlUrl, hubName} = input
    const {tenantId, eventId, electionId} = ids
    const policyId = link?.policyId
    const ballotHex = link ? bytesToHex(link.ballotId) : undefined
    const seedHex = link ? bytesToHex(link.seed) : undefined

    useEffect(() => {
        const controller = new AbortController()
        const {signal} = controller
        const {loadSdk, fetch, now, openService, location} = depsRef.current
        const route: IAuditedIds = {tenantId, eventId, electionId}
        const named: IHubIdentity = hubName ? {name: hubName} : {}
        const opts = {...(fetch ? {fetch} : {}), signal}
        const show = (next: Partial<IState> & {phase: EAuditedPhase}) => {
            if (!signal.aborted) setState((s) => ({...s, ...next}))
        }
        setState({phase: EAuditedPhase.LOADING, hub: named, checks: WAITING})
        if (!ballotHex || !seedHex || !policyId) {
            show({phase: noLink ?? EAuditedPhase.BAD_LINK})
            return () => controller.abort()
        }
        const target: IAuditedLink = {
            policyId,
            ballotId: hexToBytes(ballotHex),
            seed: hexToBytes(seedHex),
        }
        void (async () => {
            try {
                const sdk = await loadSdk()
                const trackingId = sdk.verify.trackingId(target.ballotId)
                show({phase: EAuditedPhase.LOADING, trackingId})
                const loaded = await loadAuditedPolicy(sdk, publicBucketUrl, route, policyId, opts)
                if (!loaded.ok) {
                    show({
                        phase:
                            loaded.problem === EPolicyProblem.OTHER_ELECTION
                                ? EAuditedPhase.OTHER_ELECTION
                                : EAuditedPhase.NO_POLICY,
                    })
                    return
                }
                const {view} = loaded
                const hub = hubIdentity(view.policy, hubName, location())
                show({phase: EAuditedPhase.LOADING, view, hub})

                const found = await findBallotEntries(sdk, view.policy, trackingId, route, opts)
                if (found.kind !== EEntriesKind.FOUND) {
                    show({
                        phase:
                            found.kind === EEntriesKind.NONE
                                ? EAuditedPhase.NOT_FOUND
                                : EAuditedPhase.UNAVAILABLE,
                    })
                    return
                }
                const stage = ballotStage(found.match)
                if (stage.kind !== EStageKind.AUDITED) {
                    show({
                        phase:
                            stage.kind === EStageKind.CAST
                                ? EAuditedPhase.CAST
                                : EAuditedPhase.PENDING,
                    })
                    return
                }
                const {entry, received} = stage
                show({phase: EAuditedPhase.LOADING, entry})
                // Under ballots/v3 the Tracking ID was made in a `received`
                // entry before the audit; without one the record is wrong.
                if (!received) {
                    show({
                        phase: EAuditedPhase.RECORD_FAILED,
                        checks: {...WAITING, record: ECheckState.FAILED},
                    })
                    return
                }

                const page = location().split("#")[0]
                const reference = auditedReference(sdk, view, found.match, entry, page)
                const [proof, located] = await Promise.all([
                    proveAudited(sdk, view, route, trackingId, reference, {
                        ...opts,
                        ...(now ? {now} : {}),
                    }),
                    locateBallot(graphqlUrl, route, trackingId, opts),
                ])
                if (proof === ERecordProof.FAILED) {
                    show({
                        phase: EAuditedPhase.RECORD_FAILED,
                        checks: {...WAITING, record: ECheckState.FAILED},
                    })
                    return
                }
                if (proof === ERecordProof.UNAVAILABLE) {
                    show({phase: EAuditedPhase.UNAVAILABLE})
                    return
                }
                const recordDone = {...WAITING, record: ECheckState.DONE}
                if (located.kind !== ELocateKind.FOUND) {
                    show({
                        phase:
                            located.kind === ELocateKind.NOT_FOUND
                                ? EAuditedPhase.NO_CONTENT
                                : EAuditedPhase.UNAVAILABLE,
                        checks: recordDone,
                    })
                    return
                }
                const part = asPublicPart(located.publicPart)
                if (!part) {
                    show({phase: EAuditedPhase.UNCHECKED, checks: recordDone})
                    return
                }
                const shortLen = sdk.verify.shortLength(BigInt(part.tracking.head_size || "0"))
                {
                    const proved = await proveReceived(
                        sdk,
                        view,
                        found.match,
                        received,
                        part.tracking,
                        page,
                        {...opts, ...(now ? {now} : {})}
                    )
                    if (proved === EReceivedProof.MISMATCH) {
                        show({
                            phase: EAuditedPhase.MISMATCH,
                            audit: {
                                outcome: EAuditOutcome.MISMATCH,
                                failure: EAuditFailure.TRACKING,
                            },
                            shortLen,
                            checks: {...recordDone, secret: ECheckState.FAILED},
                        })
                        return
                    }
                    if (proved === EReceivedProof.FAILED) {
                        show({
                            phase: EAuditedPhase.RECORD_FAILED,
                            checks: {...WAITING, record: ECheckState.FAILED},
                        })
                        return
                    }
                    if (proved === EReceivedProof.UNAVAILABLE) {
                        show({phase: EAuditedPhase.UNAVAILABLE})
                        return
                    }
                }
                const audit = openAuditedBallot(sdk, openService(), {
                    policy: view.policy,
                    eventId,
                    electionId,
                    part,
                    ballotId: target.ballotId,
                    seed: target.seed,
                    // head0 is checked as fresh when the ballot box accepted
                    // the ballot, which the log proved, not at the device's time.
                    now: received.acceptedAt,
                })
                if (audit.outcome === EAuditOutcome.MISMATCH) {
                    show({
                        phase: EAuditedPhase.MISMATCH,
                        audit,
                        shortLen,
                        checks: {
                            ...recordDone,
                            ...(audit.failure === EAuditFailure.SEED
                                ? {secret: ECheckState.DONE, decoded: ECheckState.FAILED}
                                : {secret: ECheckState.FAILED}),
                        },
                    })
                    return
                }
                if (audit.outcome === EAuditOutcome.NOT_VERIFIABLE) {
                    show({phase: EAuditedPhase.UNCHECKED, audit, shortLen, checks: recordDone})
                    return
                }
                show({
                    phase: EAuditedPhase.READY,
                    audit,
                    shortLen,
                    checks: {
                        record: ECheckState.DONE,
                        secret: ECheckState.DONE,
                        decoded: ECheckState.DONE,
                    },
                })
            } catch (e) {
                if (signal.aborted) return
                console.error("Failed to check the audited ballot:", e)
                show({phase: EAuditedPhase.UNAVAILABLE})
            }
        })()
        return () => controller.abort()
    }, [
        tenantId,
        eventId,
        electionId,
        ballotHex,
        seedHex,
        policyId,
        noLink,
        publicBucketUrl,
        graphqlUrl,
        hubName,
        attempt,
    ])

    const retry = useCallback(() => setAttempt((n) => n + 1), [])
    return {...state, retry}
}
