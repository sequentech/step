// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useContext, useEffect, useRef, useState} from "react"
import {useApolloClient, useMutation} from "@apollo/client/react"
import {useTranslation} from "react-i18next"
import {
    EReceiptsPolicy,
    IAuditableBallot,
    IAuditableMultiBallot,
    IAuditableSingleBallot,
    escapeTranslationValues,
} from "@sequentech/ui-core"
import {ReceiveBallotMutation} from "../gql/graphql"
import {RECEIVE_BALLOT} from "../queries/ReceiveBallot"
import {provideBallotService} from "../services/BallotService"
import {castVoteErrorMessage, isTrackingUnavailable} from "../services/CastVoteErrors"
import {CastBallotsErrorType} from "../services/VotingPortalError"
import {EStageCheck, IReceiptView, runCastReceipt} from "../services/vitrine/castReceipt"
import type {ITransparency} from "../services/vitrine/presentation"
import {pinnedPolicy} from "../services/vitrine/boothCheck"
import {fetchHead0, IHead0} from "../services/vitrine/head0"
import {IVitrineSdk, loadVitrineSdk} from "../services/vitrine/sdk"
import {trackingDigestHex, trackingIdOf} from "../services/vitrine/trackingId"
import {
    checkTrackingAnswer,
    proveAnsweredHead,
    checkTrackingWithoutKey,
    ETrackingDecision,
    hasVrfKey,
    isTransparencyOn,
    IVerifiedTracking,
    trackingDecision,
    TTrackingAnswer,
    TTrackingCheck,
} from "../services/vitrine/trackingV3"
import {ETransparencyMode} from "../services/vitrine/types"
import {voterContextFor} from "../services/vitrine/voterContext"
import {voterForward} from "../services/vitrine/forward"
import {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"
import {useAppDispatch, useAppSelector} from "../store/hooks"
import {
    IReceivedBallotV3,
    selectReceivedBallot,
    selectReceivedBallotId,
    setReceivedBallot,
} from "../store/receivedBallots/receivedBallotsSlice"
import {markBallotSent} from "../store/receivedBallots/sentBallotMarker"
import {AuthContext} from "../providers/AuthContextProvider"

export enum EReceiveBallotStatus {
    NOT_REQUIRED = "not-required",
    PENDING = "pending",
    RECEIVED = "received",
    FAILED = "failed",
}

/** Whether a ballot the ballot box doesn't sign for at review is read by its
 * hash. With transparency on, the log holds it under its Tracking ID, which
 * the cast's answer doesn't give: the hash is that ID only under a policy
 * without a VRF key (Tracking ID v1). */
export enum EHashCode {
    /** The hash is the ballot's code. */
    YES = "yes",
    /** The ballot has no code this device can show. */
    NO = "no",
    /** This device is reading the event's policy. */
    CHECKING = "checking",
}

export interface IReceiveBallotState {
    status: EReceiveBallotStatus
    // For a ballot the ballot box doesn't receive at review: whether its hash
    // is its code. Absent when it is (no transparency, a demo or a preview).
    hashCode?: EHashCode
    // The ballot box's key for the ballot, once this device has checked its
    // signature. It is what the cast request names, never what the voter reads.
    ballotId?: string
    // The Tracking ID the voter reads. With Tracking ID v3 it is known only
    // once this device has checked the ballot box's answer (its VRF proof, the
    // ID it gives and head0's signature); until then the review screen says
    // it is getting the code, and when the check fails it shows none.
    trackingId?: string
    // 8, or 12 from about a million ballots.
    shortLen?: 8 | 12
    // Why the ballot box's Tracking ID answer did not check, if it didn't.
    trackingProblem?: string
    // The check of the ballot's `received` entry in the ballots log, for events
    // with transparency on; it upgrades while the review screen is open.
    view?: IReceiptView
    errorMsg?: string
}

interface IReceiveBallotParams {
    ballotStyle?: IBallotStyle
    auditableBallot?: IAuditableBallot
    ballotHash?: string
    isMultiContest: boolean
    // The event's transparency: with it on, the ballot box's answer must come
    // with a receipt (or a promise) for the ballot's `received` entry.
    transparency?: ITransparency
    // Nothing reaches the ballot box: a demo ballot, or no ballot at all.
    skip: boolean
}

/** Extra sends of a ballot the box answered with `tracking-unavailable`,
 * and the wait before the first (doubled before the second). */
const TRACKING_RETRIES = 2
const TRACKING_RETRY_MS = 1500

export const isReceivedAtReview = (ballotStyle?: IBallotStyle): boolean =>
    ballotStyle?.ballot_eml.election_event_presentation?.receipts?.policy ===
    EReceiptsPolicy.SIGNED_BY_BALLOT_BOX

/** The sealed policy this device checks the event against, if any. */
export const policyFor = async (
    sdk: IVitrineSdk,
    transparency: ITransparency | undefined,
    context: () => Promise<{policy?: string | null} | undefined>
) => {
    if (!transparency || transparency.mode === ETransparencyMode.DISABLED) return undefined
    const ctx =
        transparency.mode === ETransparencyMode.PRIVATE
            ? await context().catch(() => undefined)
            : undefined
    const pinned = pinnedPolicy(sdk, transparency.mode, transparency.vitrine, ctx?.policy)
    return pinned.ok ? pinned.policy : undefined
}

/**
 * Whether a ballot cast with no receipt (receipts DISABLED) may show the ID
 * the portal knows for it. With transparency on, the ballot box logs it under
 * a Tracking ID v3 the cast's answer doesn't give, so this device can neither
 * know nor check it: no code then, unless the pinned policy has no VRF key
 * (its log keeps v1 IDs). Without transparency, the portal's ID stays.
 */
export const castWithoutReceiptHasCode = async (
    transparency: ITransparency | undefined,
    context: () => Promise<{policy?: string | null} | undefined>
): Promise<boolean> => {
    if (!isTransparencyOn(transparency)) return true
    try {
        const sdk = await loadVitrineSdk()
        const policy = await policyFor(sdk, transparency, context)
        return !!policy && !hasVrfKey(policy)
    } catch {
        return false
    }
}

/** The code the confirmation shows for a ballot cast with no receipt. */
export type TCastWithoutReceiptCode =
    | {kind: "hash"}
    | {kind: "tracking"; tracking: IVerifiedTracking}
    | {kind: "none"; reason?: string}

/**
 * The code of a ballot cast with no receipt (receipts DISABLED), from the
 * cast's answer. With transparency on, the ballot box logs it under a
 * Tracking ID v3 and `insert_cast_vote` answers its `tracking`, which this
 * device checks with the pinned policy's VRF key exactly as it checks
 * `receive_ballot`'s; only then is the code shown (the same verified code the
 * log holds). Under a policy without a VRF key the hash stays the code; with
 * no checkable answer, no code. Without transparency, the hash stays.
 */
export const castWithoutReceiptCode = async (i: {
    transparency: ITransparency | undefined
    context: () => Promise<{policy?: string | null} | undefined>
    eventId: string
    electionId: string
    ballotHash: string
    /** The cast's `content` (the signed hashable ballot JSON). */
    content: string
    answer: TTrackingAnswer | null | undefined
}): Promise<TCastWithoutReceiptCode> => {
    if (!isTransparencyOn(i.transparency)) return {kind: "hash"}
    try {
        const sdk = await loadVitrineSdk()
        const policy = await policyFor(sdk, i.transparency, i.context)
        const decision = trackingDecision({transparencyOn: true, policy, hasAnswer: !!i.answer})
        if (decision.kind === ETrackingDecision.LEGACY) return {kind: "hash"}
        if (decision.kind !== ETrackingDecision.CHECK) {
            return {kind: "none", reason: decision.kind === ETrackingDecision.PROBLEM ? decision.reason : "input"}
        }
        let voterSigningPk: string | null = null
        try {
            const pk = (JSON.parse(i.content) as {voter_signing_pk?: unknown}).voter_signing_pk
            voterSigningPk = typeof pk === "string" ? pk : null
        } catch {
            return {kind: "none", reason: "input"}
        }
        const check = checkTrackingAnswer(sdk, {
            policy: policy!,
            eventId: i.eventId,
            electionId: i.electionId,
            ballotHash: i.ballotHash,
            voterSigningPk,
            answer: i.answer!,
        })
        return check.ok ? {kind: "tracking", tracking: check.tracking} : {kind: "none", reason: check.reason}
    } catch {
        return {kind: "none", reason: "input"}
    }
}

/**
 * Sends the voter-signed ballot to the ballot box when the review screen
 * opens, with head0: the ballots log's checkpoint this device verified, when
 * it has one within two seconds. The Tracking ID shows once this device has
 * checked the ballot box's VRF answer (Tracking ID v3); the ballot counts as
 * received only once the ballot box has stored and signed it, this device has
 * checked that signature and, with transparency on, the log's receipt or
 * promise for its `received` entry.
 */
export const useReceiveBallot = ({
    ballotStyle,
    auditableBallot,
    ballotHash,
    isMultiContest,
    transparency,
    skip,
}: IReceiveBallotParams): IReceiveBallotState => {
    const client = useApolloClient()
    const {t} = useTranslation()
    const dispatch = useAppDispatch()
    const {userId} = useContext(AuthContext)
    const [receiveBallot] = useMutation<ReceiveBallotMutation>(RECEIVE_BALLOT)
    const {toHashableBallot, toHashableMultiBallot, verifyReceivedBallot} = provideBallotService()
    const required = isReceivedAtReview(ballotStyle) && !skip
    const electionId = ballotStyle?.election_id ?? ""
    const receivedBallotId = useAppSelector(selectReceivedBallotId(electionId, ballotHash))
    const storedReceived = useAppSelector(selectReceivedBallot(electionId))
    const [failure, setFailure] = useState<{errorMsg: string}>()
    // The same ballot is sent once: going back to the ballot makes a new one.
    const sentBallotHash = useRef<string | undefined>(undefined)
    const [view, setView] = useState<IReceiptView>()
    const checking = useRef<AbortController | undefined>(undefined)
    useEffect(() => () => checking.current?.abort(), [])
    // The Tracking ID once checked, for this ballot.
    const [checked, setChecked] = useState<{
        ballotHash: string
        tracking?: IVerifiedTracking
        legacyId?: string
        problem?: string
    }>()

    // A ballot cast with no receipt at review, with transparency on: its hash
    // is its code only under a policy without a VRF key.
    const unsigned =
        !!ballotStyle && !isReceivedAtReview(ballotStyle) && !skip && isTransparencyOn(transparency)
    const unsignedKey = `${ballotStyle?.election_event_id}/${electionId}`
    const [hashCode, setHashCode] = useState<{key: string; ok: boolean}>()
    const transparencyMode = transparency?.mode
    useEffect(() => {
        if (!unsigned || !ballotStyle) return
        let live = true
        const eventId = ballotStyle.election_event_id
        const key = `${eventId}/${ballotStyle.election_id}`
        void castWithoutReceiptHasCode(transparency, () =>
            voterContextFor(client, eventId, ballotStyle.election_id)
        ).then((ok) => {
            if (live) setHashCode({key, ok})
        })
        return () => {
            live = false
        }
        // The policy is the event's: its transparency mode and IDs name it.
    }, [unsigned, ballotStyle?.election_event_id, ballotStyle?.election_id, transparencyMode])

    useEffect(() => {
        if (
            !required ||
            !ballotStyle ||
            !auditableBallot ||
            !ballotHash ||
            receivedBallotId ||
            sentBallotHash.current === ballotHash
        ) {
            return
        }
        sentBallotHash.current = ballotHash
        setFailure(undefined)
        const setErrorMsg = (errorMsg: string) => setFailure({errorMsg})

        const send = async () => {
            const ballotBoxKey = ballotStyle.ballot_eml.ballot_box_key
            const {voter_signing_pk, voter_ballot_signature} = auditableBallot
            if (!ballotBoxKey || !voter_signing_pk || !voter_ballot_signature) {
                setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}`))
                return
            }

            // head0: never blocks; with none, the ballot box uses its own.
            const eventId = ballotStyle.election_event_id
            const context = () => voterContextFor(client, eventId, ballotStyle.election_id)
            let sdk: IVitrineSdk | undefined
            let policy: Awaited<ReturnType<typeof policyFor>>
            let head0: IHead0 | undefined
            try {
                if (transparency && transparency.mode !== ETransparencyMode.DISABLED) {
                    sdk = await loadVitrineSdk()
                    policy = await policyFor(sdk, transparency, context)
                    // A private event's log is reached through Harvest only.
                    if (policy && transparency.mode === ETransparencyMode.PUBLIC) {
                        head0 = await fetchHead0(sdk, policy)
                    }
                }
            } catch {
                head0 = undefined
            }

            let answer: NonNullable<ReceiveBallotMutation["receive_ballot"]>
            try {
                const hashableBallot = isMultiContest
                    ? toHashableMultiBallot(auditableBallot as IAuditableMultiBallot)
                    : toHashableBallot(auditableBallot as IAuditableSingleBallot)
                const variables = {
                    electionId: ballotStyle.election_id,
                    ballotId: ballotHash,
                    content: JSON.stringify(hashableBallot),
                    ...(head0 ? {head0: head0.note} : {}),
                }
                // `tracking-unavailable`: the box stored nothing and the same
                // request is idempotent, so it is sent again, twice at most,
                // before the voter is asked to try again.
                let result: Awaited<ReturnType<typeof receiveBallot>> | undefined
                for (let attempt = 0; ; attempt++) {
                    try {
                        result = await receiveBallot({variables})
                        if (!result.error || !isTrackingUnavailable(result.error)) break
                        if (attempt >= TRACKING_RETRIES) throw result.error
                    } catch (error) {
                        if (!isTrackingUnavailable(error) || attempt >= TRACKING_RETRIES) {
                            throw error
                        }
                    }
                    await new Promise((r) => setTimeout(r, TRACKING_RETRY_MS * (attempt + 1)))
                }
                const received = result?.data?.receive_ballot
                if (result?.error || !received) {
                    console.log(result?.error?.message)
                    setErrorMsg(
                        t(`reviewScreen.error.${CastBallotsErrorType.UNABLE_TO_FETCH_DATA}`)
                    )
                    return
                }
                answer = received
            } catch (error) {
                console.log(error)
                setErrorMsg(castVoteErrorMessage(error, t))
                return
            }

            // The signature must cover what this device sent, so only the
            // time, the key and the signatures are taken from the answer.
            let receivedBallot: IReceivedBallotV3 = {
                tenant_id: ballotStyle.tenant_id,
                election_event_id: ballotStyle.election_event_id,
                election_id: ballotStyle.election_id,
                ballot_hash: ballotHash,
                voter_signing_pk,
                voter_ballot_signature,
                received_at: answer.received_at,
                key_id: answer.key_id,
                received_signature: answer.received_signature,
                ballot_id: answer.ballot_id,
            }
            try {
                verifyReceivedBallot(ballotBoxKey, receivedBallot)
            } catch (error) {
                console.error("The ballot box's receipt does not verify:", error)
                setErrorMsg(
                    t(
                        `reviewScreen.error.${CastBallotsErrorType.INCONSISTENT_HASH}`,
                        escapeTranslationValues({
                            ballotId: answer.ballot_id,
                            auditableBallotHash: ballotHash,
                        })
                    )
                )
                return
            }

            // Tracking ID v3: the code shows only once its answer checks. It
            // fails closed: with transparency on, or a VRF key in the policy,
            // no code shows without a checked answer (trackingDecision).
            let tracking: IVerifiedTracking | undefined
            let legacyId: string | undefined
            const decision = trackingDecision({
                transparencyOn: isTransparencyOn(transparency),
                policy,
                hasAnswer: !!answer.tracking,
            })
            let check: TTrackingCheck | undefined
            if (decision.kind === ETrackingDecision.PROBLEM) {
                check = {ok: false, reason: decision.reason}
            } else if (decision.kind === ETrackingDecision.LEGACY) {
                legacyId = trackingIdOf(ballotHash, voter_signing_pk)
                if (legacyId) receivedBallot = {...receivedBallot, legacyTrackingId: legacyId}
            } else {
                try {
                    sdk = sdk ?? (await loadVitrineSdk())
                    const input = {
                        eventId,
                        electionId: ballotStyle.election_id,
                        ballotHash,
                        voterSigningPk: voter_signing_pk,
                        answer: answer.tracking!,
                    }
                    check =
                        decision.kind === ETrackingDecision.CHECK
                            ? checkTrackingAnswer(sdk, {
                                  ...input,
                                  policy: policy!,
                                  ...(head0 ? {sentHead: head0.checkpoint} : {}),
                              })
                            : checkTrackingWithoutKey(sdk, input)
                    if (check.ok && decision.kind === ETrackingDecision.CHECK && head0) {
                        check = await proveAnsweredHead(sdk, {
                            policy: policy!,
                            sentHead: head0.checkpoint,
                            tracking: check.tracking,
                        })
                    }
                } catch {
                    check = {ok: false, reason: "input"}
                }
            }
            if (check && !check.ok) {
                // No code, and the problem says so; voting stays possible:
                // extra checks never block a vote.
                console.error("The ballot box's Tracking ID does not check:", check.reason)
                receivedBallot = {...receivedBallot, trackingProblem: check.reason}
                setChecked({ballotHash, problem: check.reason})
                dispatch(setReceivedBallot({electionId: ballotStyle.election_id, receivedBallot}))
                setErrorMsg(t("reviewScreen.error.trackingUnchecked"))
                return
            }
            if (check?.ok) {
                tracking = check.tracking
                receivedBallot = {...receivedBallot, tracking}
            }
            const trackingId = tracking?.trackingId ?? legacyId

            // With transparency on, the stage counts as reached when the log's
            // receipt (or an acceptable promise) for the `received` entry checks.
            // A queued entry, or a log that cannot be reached, leaves the ballot
            // box's own signature, checked above, and the log is asked again.
            // The check then goes on while the review screen is open: the
            // received ballot climbs to witnesses and anchors, as a cast one
            // does, and keeps its Not cast tag.
            if (transparency && transparency.mode !== ETransparencyMode.DISABLED) {
                const digest =
                    tracking?.digest ?? (trackingId && (await trackingDigestHex(trackingId)))
                if (!digest) {
                    setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.NOT_RECEIVED}`))
                    return
                }
                checking.current?.abort()
                const controller = new AbortController()
                checking.current = controller
                const {election_id: electionId} = ballotStyle
                const check = await new Promise<EStageCheck>((resolve) => {
                    void runCastReceipt({
                        cast: answer.vitrine ?? null,
                        target: {
                            eventId,
                            electionId,
                            stage: "received",
                            ballotId: digest,
                            ...(tracking ? {tail: tracking.tail} : {}),
                        },
                        transparency,
                        context: () => voterContextFor(client, eventId, electionId),
                        forward: voterForward(client, eventId),
                        signal: controller.signal,
                        onChecked: resolve,
                        onView: setView,
                    }).then(() => resolve(EStageCheck.FAILED))
                })
                if (check === EStageCheck.FAILED) {
                    setErrorMsg(t(`reviewScreen.error.${CastBallotsErrorType.NOT_RECEIVED}`))
                    return
                }
            }
            setChecked({ballotHash, tracking, legacyId})
            dispatch(setReceivedBallot({electionId: ballotStyle.election_id, receivedBallot}))
            // A reload now drops the key that casts this ballot; the review
            // screen tells the voter when it finds this after one.
            markBallotSent({
                owner: {
                    tenantId: ballotStyle.tenant_id,
                    eventId: ballotStyle.election_event_id,
                    userId,
                },
                electionId: ballotStyle.election_id,
                trackingId: trackingId ?? "",
            })
        }
        send()
    }, [required, ballotStyle, auditableBallot, ballotHash, receivedBallotId])

    if (!required) {
        if (!unsigned) return {status: EReceiveBallotStatus.NOT_REQUIRED}
        const known = hashCode?.key === unsignedKey ? hashCode.ok : undefined
        return {
            status: EReceiveBallotStatus.NOT_REQUIRED,
            hashCode:
                known === undefined ? EHashCode.CHECKING : known ? EHashCode.YES : EHashCode.NO,
        }
    }
    // What this device checked for this ballot: in this hook, or before a
    // remount (the received ballot keeps it).
    const own = checked?.ballotHash === ballotHash ? checked : undefined
    const stored = storedReceived?.ballot_hash === ballotHash ? storedReceived : undefined
    const tracking = own?.tracking ?? stored?.tracking
    const trackingProblem = own?.problem ?? stored?.trackingProblem
    const trackingId =
        tracking?.trackingId ??
        own?.legacyId ??
        (stored && !stored.trackingProblem ? stored.legacyTrackingId : undefined)
    const code = {
        ...(trackingId ? {trackingId} : {}),
        ...(tracking ? {shortLen: tracking.shortLen} : {}),
        ...(trackingProblem ? {trackingProblem} : {}),
    }
    if (receivedBallotId) {
        return {
            status: EReceiveBallotStatus.RECEIVED,
            ballotId: receivedBallotId,
            ...code,
            // A Tracking ID answer that didn't check: the ballot can still be
            // cast, and the screen says why it shows no code.
            ...(trackingProblem ? {errorMsg: t("reviewScreen.error.trackingUnchecked")} : {}),
            view,
        }
    }
    if (failure) {
        return {status: EReceiveBallotStatus.FAILED, errorMsg: failure.errorMsg, ...code, view}
    }
    return {status: EReceiveBallotStatus.PENDING, ...code}
}
