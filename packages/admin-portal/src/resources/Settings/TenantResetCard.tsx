// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Settings → Configuration package → Danger zone: returns the tenant to what
// it was before its first configuration package, so the package and its
// roster can be imported again. The server checks everything again; this
// card only shows what it said and asks for the typed confirmation.
//
// The super-admin tenant's reset may also delete other tenants, since it is
// the only one that creates them: the card lists them, and deletes each one
// only when the admin ticks it and types its slug. The others are kept as
// they are.
//
// A reset needs a Gold sign-in less than a minute old, as publishing does.
// Without one, the confirmation waits in sessionStorage while the admin
// verifies with Gold. Back from it, the reset is sent by itself, without
// opening the dialog or typing again, also when the Settings tab is built
// again meanwhile.

import React, {useContext, useEffect, useId, useRef, useState} from "react"
import {useTranslation} from "react-i18next"
import {useLazyQuery, useMutation, useQuery} from "@apollo/client"
import {
    Alert,
    Box,
    Button,
    Checkbox,
    CircularProgress,
    Dialog,
    DialogActions,
    DialogContent,
    DialogTitle,
    FormControlLabel,
    Paper,
    Stack,
    TextField,
    Typography,
} from "@mui/material"
import {AuthContext} from "@/providers/AuthContextProvider"
import {MISSING_ALIAS, useAliasRenderer} from "@/hooks/useAliasRenderer"
import {IPermissions} from "@/types/keycloak"
import {RESET_TENANT, TENANT_RESET_PREVIEW} from "@/queries/TenantReset"
import {GET_PACKAGE_TASK} from "@/queries/ApplyConfigurationPackage"

const ROLE = {headers: {"x-hasura-role": IPermissions.TENANT_RESET}}
const POLL_INTERVAL_MS = 3000
/** How often an open dialog reads the preview again: what stops a reset
 * changes meanwhile, as when a ballot box is sealed or voting closes. */
export const PREVIEW_REFRESH_MS = 10_000

/** The Settings tab this card is on, so the Gold sign-in comes back to it. */
export const CONFIGURATION_PACKAGE_TAB_ID = "configuration-package"
/** Where a confirmed reset waits while the admin verifies with Gold. */
export const PENDING_RESET_KEY = "tenant-reset-pending"
/** A confirmation older than this is dropped instead of sent. */
export const PENDING_RESET_MAX_AGE_MS = 5 * 60 * 1000
/** The return URL's parameter that ties the Gold sign-in to the reset. */
export const PENDING_RESET_PARAM = "resetGold"

export interface PendingReset {
    tenantId: string
    confirmation: string
    phrase: string
    /** The IDs of the other tenants chosen to delete. */
    deleteTenants: string[]
    /** The slug typed for each tenant to delete, by tenant ID. */
    typedTenants: Record<string, string>
    /** The admin who confirmed it: only they send it. */
    userId: string
    savedAt: number
    /** Also in the Gold return URL: only that return resumes the reset. */
    nonce: string
}

const isTypedTenants = (value: unknown): value is Record<string, string> =>
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    Object.values(value).every((slug) => typeof slug === "string")

/** The tenant's confirmed reset waiting for Gold, if it is recent and this
 * page is the return from its own Gold sign-in: one abandoned midway is
 * never sent by a later, unrelated Gold sign-in. */
export const readPendingReset = (
    tenantId: string,
    now = Date.now(),
    url = window.location.href
): PendingReset | null => {
    let raw: string | null
    try {
        raw = window.sessionStorage.getItem(PENDING_RESET_KEY)
    } catch {
        return null
    }
    if (!raw) return null
    try {
        const pending = JSON.parse(raw) as Partial<PendingReset>
        const age = now - (pending.savedAt ?? Number.NaN)
        const returned = new URL(url).searchParams.get(PENDING_RESET_PARAM)
        return pending.tenantId === tenantId &&
            typeof pending.confirmation === "string" &&
            typeof pending.phrase === "string" &&
            Array.isArray(pending.deleteTenants) &&
            pending.deleteTenants.every((id) => typeof id === "string") &&
            isTypedTenants(pending.typedTenants) &&
            typeof pending.userId === "string" &&
            pending.userId !== "" &&
            typeof pending.nonce === "string" &&
            pending.nonce !== "" &&
            returned === pending.nonce &&
            age >= 0 &&
            age <= PENDING_RESET_MAX_AGE_MS
            ? (pending as PendingReset)
            : null
    } catch {
        return null
    }
}

const clearPendingReset = () => {
    try {
        window.sessionStorage.removeItem(PENDING_RESET_KEY)
    } catch {
        // Nothing waits when storage is unavailable.
    }
}

/** This page on the configuration package tab, where Gold comes back to. */
const goldReturnUrl = (nonce: string): string => {
    const url = new URL(window.location.href)
    url.searchParams.delete("tabIndex")
    url.searchParams.set("tabId", CONFIGURATION_PACKAGE_TAB_ID)
    url.searchParams.set(PENDING_RESET_PARAM, nonce)
    return url.toString()
}

/** Drops the Gold return's parameter once its reset is over. */
const forgetGoldReturn = () => {
    const url = new URL(window.location.href)
    if (!url.searchParams.has(PENDING_RESET_PARAM)) return
    url.searchParams.delete(PENDING_RESET_PARAM)
    window.history.replaceState(window.history.state, "", url.toString())
}

/** A reset back from its Gold sign-in, kept in this page's memory. The
 * sessionStorage copy is read once, so a reload never sends it again, but
 * the Settings tab can be built again while the reset waits for its preview
 * or runs: the card built again carries on with it. */
interface ResumedReset {
    pending: PendingReset
    /** waiting: sent once the new preview allows it; incomplete: the Gold
     * sign-in did not complete; refused: not sent, or the server refused
     * it; sending: the request is on its way; sent: its task runs. */
    state: "waiting" | "incomplete" | "refused" | "sending" | "sent"
    /** Settles with the reset's task, while it is sending. */
    request?: Promise<string>
    taskId?: string
    error?: string
}

let resumedReset: ResumedReset | null = null

/** The reset this card carries on with: the one just back from its Gold
 * sign-in, or the one an earlier card on this page took, while the address
 * is still that return's. */
const resumeReset = (tenantId: string): ResumedReset | null => {
    const pending = readPendingReset(tenantId)
    // The same return read again, as StrictMode does, keeps its one record:
    // a second one could send the reset again.
    if (pending && pending.nonce !== resumedReset?.pending.nonce) {
        resumedReset = {pending, state: "waiting"}
    }
    const returned = new URL(window.location.href).searchParams.get(PENDING_RESET_PARAM)
    return resumedReset?.pending.tenantId === tenantId && resumedReset.pending.nonce === returned
        ? resumedReset
        : null
}

/** Ends the resumed reset: a card built later starts afresh. */
const endResumedReset = () => {
    resumedReset = null
    forgetGoldReturn()
}

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e))

/** An election event or election as a refusal names it: what the sidebar
 * tree reads its name from. */
export interface NamedRecord {
    id: string
    presentation?: unknown
    labels?: unknown
}

/** The ballots of one election that stop a reset: those cast, and its
 * ballot boxes sealed. */
export interface ElectionBallots {
    election_event: NamedRecord
    election: NamedRecord
    cast: number
    sealed: number
}

// Servers before rc.61 send no names.
export type Refusal =
    | {kind: "disabled"}
    | {kind: "other_tenant"; tenant_id: string; slug: string; refusal: Refusal}
    | {kind: "operator_provisioned"; tables: string[]}
    | {kind: "nothing_to_reset"}
    | {kind: "task_running"; task_id: string; name: string}
    | {
          kind: "voting_open"
          election_event_id: string
          election_event?: NamedRecord
          /** The elections with voting open: none when only the event's is. */
          elections?: NamedRecord[]
      }
    | {kind: "locked_down"; election_event_id: string; election_event?: NamedRecord}
    | {
          kind: "ballots"
          cast: number
          sealed: number
          overridable: boolean
          /** By election; ballots of events deleted earlier are in none. */
          elections?: ElectionBallots[]
      }
    | {kind: "ballots_unknown"}
    | {kind: "caller_access"; access: CallerRefusal}

/** Why the admin doing the reset can't: they would lose their access, or
 * the restore can't give back the emails it should. */
export type CallerRefusal =
    | {reason: "groups_deleted"; groups: string[]}
    | {reason: "roles_lost"; roles: string[]}
    | {reason: "emails_held"; emails: string[]; why: string}

/** The reason a failed reset's task logged, without the log's own prefixes. */
export const failureReason = (logs: unknown): string | undefined => {
    if (!Array.isArray(logs)) return undefined
    const text = (logs as {log_text?: unknown}[])
        .map((log) => log?.log_text)
        .filter((text): text is string => typeof text === "string" && text.startsWith("Error"))
        .pop()
    return text?.replace(/^Error:\s*/, "").replace(/^Error resetting the tenant:\s*/, "")
}

/** Whether a reset's task got as far as its claim, which locks the tenant
 * and records what the cleanup needs. */
const claimed = (annotations: unknown): boolean =>
    typeof annotations === "object" && annotations !== null && "reset_manifest" in annotations

/** Another tenant, which the super-admin tenant's reset deletes only when
 * the admin chooses it. */
export interface OtherTenant {
    id: string
    slug: string
    election_events: {id: string; name: string | null}[]
    rows: number
    cast_ballots: number
    sealed_ballots: number
    /** Why it can't be deleted now: they count only when it is chosen. */
    refusals: Refusal[]
}

export interface TenantResetPreview {
    enabled: boolean
    has_baseline: boolean
    baseline_captured_at: string | null
    resetting: boolean
    election_events: {id: string; name: string | null}[]
    rows: Record<string, number>
    cast_ballots: number
    sealed_ballots: number
    refusals: Refusal[]
    erase_ballots_phrase: string
    /** What the admin types to confirm. */
    confirmation_phrase: string
    /** For the super-admin tenant, the other tenants its reset may delete. */
    other_tenants?: OtherTenant[]
}

const lifted = (r: Refusal, eraseBallots: boolean): boolean =>
    (r.kind === "ballots" && r.overridable && eraseBallots) ||
    (r.kind === "other_tenant" && lifted(r.refusal, eraseBallots))

/** The refusals of a reset that deletes `chosen` of the other tenants: the
 * tenant's own, and those of each tenant chosen. Deleting a tenant is
 * something to reset. */
export const refusalsWithChosen = (
    preview: TenantResetPreview,
    chosen: OtherTenant[]
): Refusal[] => [
    ...preview.refusals.filter((r) => chosen.length === 0 || r.kind !== "nothing_to_reset"),
    ...chosen.flatMap((tenant) =>
        tenant.refusals.map(
            (refusal): Refusal => ({
                kind: "other_tenant",
                tenant_id: tenant.id,
                slug: tenant.slug,
                refusal,
            })
        )
    ),
]

/** Refusals that still stop a reset the admin confirmed. */
export const blockingRefusals = (refusals: Refusal[], eraseBallots: boolean): Refusal[] =>
    refusals.filter((r) => !lifted(r, eraseBallots))

/** A ballot refusal, of the tenant or of a tenant its reset deletes. */
const ballotRefusalOf = (r: Refusal): Extract<Refusal, {kind: "ballots"}> | undefined =>
    r.kind === "ballots" ? r : r.kind === "other_tenant" ? ballotRefusalOf(r.refusal) : undefined

const totalRows = (rows: Record<string, number>): number =>
    Object.values(rows).reduce((sum, n) => sum + n, 0)

type Phase = "idle" | "submitting" | "running" | "succeeded" | "failed" | "unknown"

/** How a failed reset ended. */
interface Failure {
    reason?: string
    /** The reset locked the tenant, or it was locked before. */
    locked: boolean
}

interface TenantResetCardProps {
    tenantId: string | null
    /** Called once a reset has run, so the page drops what it deleted. */
    onReset?: () => void
}

export const TenantResetCard: React.FC<TenantResetCardProps> = ({tenantId, onReset}) => {
    const auth = useContext(AuthContext)
    const allowed = !!tenantId && auth.isAuthorized(true, tenantId, IPermissions.TENANT_RESET)
    return allowed && tenantId ? <TenantResetCardFor tenantId={tenantId} onReset={onReset} /> : null
}

const TenantResetCardFor: React.FC<{tenantId: string; onReset?: () => void}> = ({
    tenantId,
    onReset,
}) => {
    const {t} = useTranslation()
    const auth = useContext(AuthContext)
    const aliasRenderer = useAliasRenderer()
    const titleId = useId()
    // A confirmed reset that went to verify with Gold reopens the dialog, as
    // far as it got.
    const [resume] = useState(() => resumeReset(tenantId))
    const [open, setOpen] = useState(!!resume)
    const [confirmation, setConfirmation] = useState(resume?.pending.confirmation ?? "")
    const [phrase, setPhrase] = useState(resume?.pending.phrase ?? "")
    /** The IDs of the other tenants chosen to delete. */
    const [chosenIds, setChosenIds] = useState<string[]>(resume?.pending.deleteTenants ?? [])
    /** The slug typed for each tenant to delete, by tenant ID. */
    const [typedTenants, setTypedTenants] = useState<Record<string, string>>(
        resume?.pending.typedTenants ?? {}
    )
    const [gold, setGold] = useState<"none" | "returned" | "incomplete">(
        resume?.state === "waiting"
            ? "returned"
            : resume?.state === "incomplete"
              ? "incomplete"
              : "none"
    )
    const [phase, setPhase] = useState<Phase>(
        resume?.state === "sending" ? "submitting" : resume?.state === "sent" ? "running" : "idle"
    )
    const [taskId, setTaskId] = useState<string | null>(resume?.taskId ?? null)
    const [error, setError] = useState<string | null>(resume?.error ?? null)
    // Kept: the task stops being read once the reset ended.
    const [failure, setFailure] = useState<Failure | null>(null)

    const [loadPreview, {data, loading, error: previewError, refetch}] = useLazyQuery<{
        tenant_reset_preview: TenantResetPreview
    }>(TENANT_RESET_PREVIEW, {fetchPolicy: "network-only", context: ROLE})
    const [reset] = useMutation<{reset_tenant: {task_execution: {id: string}}}>(RESET_TENANT, {
        context: ROLE,
    })
    const {
        data: taskData,
        error: taskError,
        loading: taskLoading,
        refetch: refetchTask,
    } = useQuery<{
        sequent_backend_tasks_execution: {
            id: string
            execution_status: string
            annotations: unknown
            logs: unknown
        }[]
    }>(GET_PACKAGE_TASK, {
        variables: {taskId, tenantId},
        skip: !taskId || phase !== "running",
        pollInterval: POLL_INTERVAL_MS,
        fetchPolicy: "network-only",
    })

    useEffect(() => {
        loadPreview({variables: {tenant_id: tenantId}}).catch(() => undefined)
    }, [tenantId, loadPreview])

    // It is sent once at most, and a reload never sends it again.
    // Whichever tenant it was for, a waiting reset is read from storage once:
    // one this card doesn't resume can't become sendable later.
    useEffect(() => {
        clearPendingReset()
        if (!resume) forgetGoldReturn()
        // A card built while the reset was on its way shows how it ends.
        if (resume?.state === "sending" && resume.request) void follow(resume.request)
    }, [])

    // Closing the dialog cancels the reset waiting to be sent on the Gold
    // return, also while the new preview is still loading, and one saved
    // just before the Gold redirect.
    const closeDialog = () => {
        setGold("none")
        setOpen(false)
        clearPendingReset()
        endResumedReset()
    }

    // Errors show through `previewError`.
    const reloadPreview = () => {
        refetch?.({tenant_id: tenantId})?.catch(() => undefined)
    }

    const rows = taskData?.sequent_backend_tasks_execution
    const task = rows?.[0]
    useEffect(() => {
        if (phase !== "running") return
        if (task?.execution_status === "SUCCESS") {
            setPhase("succeeded")
            endResumedReset()
            reloadPreview()
            onReset?.()
        } else if (task?.execution_status === "FAILED") {
            setFailure({
                reason: failureReason(task.logs),
                locked: claimed(task.annotations) || !!data?.tenant_reset_preview?.resetting,
            })
            setPhase("failed")
            endResumedReset()
            reloadPreview()
            // A failed reset may have deleted part of it already.
            onReset?.()
        } else if (!taskLoading && (taskError || (Array.isArray(rows) && rows.length === 0))) {
            // The task can't be read: what happened is unknown.
            setPhase("unknown")
        }
    }, [phase, task, rows, taskError, taskLoading])

    const watchAgain = () => {
        setPhase("running")
        refetchTask?.()?.catch(() => undefined)
    }

    const preview = data?.tenant_reset_preview
    const otherTenants = preview?.other_tenants ?? []
    // A tenant chosen that the preview no longer lists is not deleted.
    const tenantsToDelete = otherTenants.filter((tenant) => chosenIds.includes(tenant.id))
    const refusals = preview ? refusalsWithChosen(preview, tenantsToDelete) : []
    const ballotRefusal = refusals.map(ballotRefusalOf).find((r) => r?.overridable)
    const tenantsTyped = tenantsToDelete.every(
        (tenant) => typedTenants[tenant.id]?.trim() === tenant.slug
    )
    const eraseBallots = !!preview && phrase.trim() === preview.erase_ballots_phrase
    const blocking = blockingRefusals(refusals, eraseBallots)
    const canConfirm =
        !!preview &&
        blocking.length === 0 &&
        confirmation.trim() === preview.confirmation_phrase &&
        tenantsTyped &&
        phase === "idle" &&
        // A reset waiting for Gold is saved for its admin, known once their
        // profile loads.
        (auth.isGoldUser() || !!auth.userId)

    const openDialog = () => {
        endResumedReset()
        setConfirmation("")
        setPhrase("")
        setChosenIds([])
        setTypedTenants({})
        setError(null)
        setFailure(null)
        setGold("none")
        setPhase("idle")
        setTaskId(null)
        setOpen(true)
        reloadPreview()
    }

    const choose = (id: string, chosen: boolean) =>
        setChosenIds((ids) =>
            chosen
                ? [...ids.filter((other) => other !== id), id]
                : ids.filter((other) => other !== id)
        )

    /** Shows the reset's task once the request returns it. */
    const follow = async (request: Promise<string>) => {
        try {
            setTaskId(await request)
            setPhase("running")
        } catch (e) {
            setError(errorText(e))
            setPhase("idle")
            reloadPreview()
        }
    }

    const send = async () => {
        setPhase("submitting")
        setError(null)
        const request = (async () => {
            const result = await reset({
                variables: {
                    tenant_id: tenantId,
                    confirmation: confirmation.trim(),
                    erase_ballots_confirmation: eraseBallots ? phrase.trim() : null,
                    delete_tenant_ids: tenantsToDelete.map((tenant) => tenant.id),
                    delete_tenants_confirmation: tenantsToDelete.map(
                        (tenant) => typedTenants[tenant.id]?.trim() ?? ""
                    ),
                },
            })
            const id = result.data?.reset_tenant?.task_execution?.id
            if (!id) throw new Error(String(t("configurationPackage.reset.noTask")))
            return id
        })()
        // A card built again meanwhile follows this request, not a new one.
        if (resume && resume === resumedReset) {
            resume.state = "sending"
            resume.request = request
            request.then(
                (id) => {
                    resume.state = "sent"
                    resume.taskId = id
                },
                (e) => {
                    resume.state = "refused"
                    resume.error = errorText(e)
                }
            )
        }
        await follow(request)
    }

    const eventName = (id: string): string =>
        [
            ...(preview?.election_events ?? []),
            ...otherTenants.flatMap((tenant) => tenant.election_events),
        ].find((e) => e.id === id)?.name ?? id

    /** The name the sidebar tree shows for a record, else the one the
     * preview lists for its ID, else the ID. */
    const nameOf = (record: NamedRecord | undefined, id: string): string => {
        const name = record ? aliasRenderer(record) : MISSING_ALIAS
        return name !== MISSING_ALIAS ? name : eventName(id)
    }

    const submit = async () => {
        if (!canConfirm) return
        setError(null)
        if (auth.isGoldUser()) {
            await send()
            return
        }
        const pending: PendingReset = {
            tenantId,
            confirmation: confirmation.trim(),
            phrase: eraseBallots ? phrase.trim() : "",
            deleteTenants: tenantsToDelete.map((tenant) => tenant.id),
            typedTenants,
            userId: auth.userId,
            savedAt: Date.now(),
            nonce: `${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`,
        }
        try {
            window.sessionStorage.setItem(PENDING_RESET_KEY, JSON.stringify(pending))
            await auth.reauthWithGold(goldReturnUrl(pending.nonce), true)
        } catch (e) {
            clearPendingReset()
            setError(errorText(e))
        }
    }

    // A reset back from Gold is only for the admin who confirmed it: another
    // one signing in on this tab never sends it, nor sees what was typed.
    const otherAdmin = !!resume && !!auth.userId && auth.userId !== resume.pending.userId
    // Until then, the resumed dialog stays closed.
    const awaitingOwner = !!resume && resume === resumedReset && (!auth.userId || otherAdmin)

    // While the dialog waits for the admin, what it shows is kept current.
    const reloadRef = useRef(reloadPreview)
    reloadRef.current = reloadPreview
    const waitingForAdmin = open && !awaitingOwner && phase === "idle"
    useEffect(() => {
        if (!waitingForAdmin) return
        const timer = window.setInterval(() => reloadRef.current(), PREVIEW_REFRESH_MS)
        return () => window.clearInterval(timer)
    }, [waitingForAdmin])
    useEffect(() => {
        if (!otherAdmin) return
        setGold("none")
        setOpen(false)
        setConfirmation("")
        setPhrase("")
        setChosenIds([])
        setTypedTenants({})
        setPhase("idle")
        setTaskId(null)
        setError(null)
        endResumedReset()
    }, [otherAdmin])

    // Back from verifying with Gold: send the reset the admin confirmed, once
    // the preview read after the sign-in still allows it, and it is known
    // to be theirs. Otherwise the dialog stays open with what they typed,
    // and says why.
    useEffect(() => {
        if (gold !== "returned" || !open || !preview || loading || !auth.userId) return
        if (resume?.state !== "waiting" || otherAdmin) {
            setGold("none")
            return
        }
        if (!auth.isGoldUser()) {
            resume.state = "incomplete"
            setGold("incomplete")
            return
        }
        setGold("none")
        if (canConfirm) {
            void send()
        } else {
            resume.state = "refused"
        }
    }, [gold, preview, loading, auth.userId])

    const refusalText = (r: Refusal): string => {
        switch (r.kind) {
            case "other_tenant":
                return String(
                    t("configurationPackage.reset.refusal.other_tenant", {
                        tenant: r.slug,
                        reason: refusalText(r.refusal),
                    })
                )
            case "operator_provisioned":
                return String(
                    t("configurationPackage.reset.refusal.operator_provisioned", {
                        tables: r.tables.join(", "),
                    })
                )
            case "task_running":
                return String(t("configurationPackage.reset.refusal.task_running", {name: r.name}))
            case "voting_open":
            case "locked_down":
                return String(
                    t(`configurationPackage.reset.refusal.${r.kind}`, {
                        event: nameOf(r.election_event, r.election_event_id),
                    })
                )
            case "ballots":
                return String(
                    t(
                        r.overridable
                            ? "configurationPackage.reset.refusal.ballots_overridable"
                            : "configurationPackage.reset.refusal.ballots",
                        {cast: r.cast, sealed: r.sealed}
                    )
                )
            case "caller_access":
                return String(
                    t(`configurationPackage.reset.refusal.caller_access.${r.access.reason}`, {
                        ...(r.access.reason === "groups_deleted"
                            ? {groups: r.access.groups.join(", ")}
                            : r.access.reason === "roles_lost"
                              ? {roles: r.access.roles.join(", ")}
                              : {emails: r.access.emails.join(", ")}),
                    })
                )
            default:
                return String(t(`configurationPackage.reset.refusal.${r.kind}`))
        }
    }

    /** What a refusal names under its text: the elections with voting
     * open, and each election's ballots. */
    const refusalDetails = (r: Refusal): React.ReactNode => {
        switch (r.kind) {
            case "other_tenant":
                return refusalDetails(r.refusal)
            case "voting_open":
                return r.elections?.length ? (
                    <Box component="span" sx={{display: "block"}}>
                        {t("configurationPackage.reset.votingOpenIn", {
                            elections: r.elections.map((e) => nameOf(e, e.id)).join(", "),
                        })}
                    </Box>
                ) : null
            case "ballots": {
                const elections = r.elections ?? []
                if (elections.length === 0) return null
                const inDeletedEvents = r.cast - elections.reduce((sum, e) => sum + e.cast, 0)
                return (
                    <Box component="ul" sx={{m: 0, pl: 2}}>
                        {elections.map((e) => (
                            <li key={`${e.election_event.id}/${e.election.id}`}>
                                {t("configurationPackage.reset.ballotsIn", {
                                    event: nameOf(e.election_event, e.election_event.id),
                                    election: nameOf(e.election, e.election.id),
                                    cast: e.cast,
                                    sealed: e.sealed,
                                })}
                            </li>
                        ))}
                        {inDeletedEvents > 0 && (
                            <li>
                                {t("configurationPackage.reset.ballotsInDeletedEvents", {
                                    cast: inDeletedEvents,
                                })}
                            </li>
                        )}
                    </Box>
                )
            }
            default:
                return null
        }
    }

    return (
        <Paper
            variant="outlined"
            sx={{p: 2, mt: 3, borderColor: "error.main"}}
            data-testid="tenant-reset-card"
        >
            <Typography variant="h6" component="h3" color="error" sx={{m: 0}}>
                {t("configurationPackage.reset.title")}
            </Typography>
            <Typography variant="body2" sx={{mt: 1}}>
                {t("configurationPackage.reset.explain")}
            </Typography>
            {preview?.resetting && (
                <Alert severity="warning" sx={{mt: 1}} data-testid="tenant-reset-unfinished">
                    {t("configurationPackage.reset.unfinished")}
                </Alert>
            )}
            {preview &&
                !preview.has_baseline &&
                !preview.refusals.some((r) => r.kind === "nothing_to_reset") && (
                    <Typography
                        variant="body2"
                        color="text.secondary"
                        sx={{mt: 1}}
                        data-testid="tenant-reset-no-baseline"
                    >
                        {t("configurationPackage.reset.noBaseline")}
                    </Typography>
                )}
            <Box sx={{mt: 2}}>
                <Button
                    variant="outlined"
                    color="error"
                    onClick={openDialog}
                    disabled={loading && !preview && !previewError}
                >
                    {preview?.resetting
                        ? t("configurationPackage.reset.finish")
                        : t("configurationPackage.reset.open")}
                </Button>
            </Box>

            <Dialog
                open={open && !awaitingOwner}
                onClose={() => phase !== "submitting" && phase !== "running" && closeDialog()}
                aria-labelledby={titleId}
                maxWidth="sm"
                fullWidth
            >
                <DialogTitle id={titleId}>
                    {t("configurationPackage.reset.dialogTitle")}
                </DialogTitle>
                <DialogContent>
                    {!preview && previewError && !loading ? (
                        <Alert
                            severity="error"
                            data-testid="tenant-reset-preview-error"
                            action={
                                <Button color="inherit" size="small" onClick={reloadPreview}>
                                    {t("configurationPackage.reset.retry")}
                                </Button>
                            }
                        >
                            {t("configurationPackage.reset.previewFailed")}
                            <Box component="span" sx={{display: "block", mt: 1}}>
                                {previewError.message}
                            </Box>
                        </Alert>
                    ) : phase === "unknown" ? (
                        <Alert
                            severity="warning"
                            data-testid="tenant-reset-unknown"
                            action={
                                <Button color="inherit" size="small" onClick={watchAgain}>
                                    {t("configurationPackage.reset.checkAgain")}
                                </Button>
                            }
                        >
                            {t("configurationPackage.reset.unknown")}
                        </Alert>
                    ) : !preview || (loading && phase === "idle") ? (
                        <Stack direction="row" spacing={1} alignItems="center" role="status">
                            <CircularProgress size={20} />
                            <Typography>{t("configurationPackage.reset.loading")}</Typography>
                        </Stack>
                    ) : phase === "running" || phase === "submitting" ? (
                        <Stack direction="row" spacing={1} alignItems="center" role="status">
                            <CircularProgress size={20} />
                            <Typography>{t("configurationPackage.reset.running")}</Typography>
                        </Stack>
                    ) : phase === "succeeded" ? (
                        <Alert severity="success" data-testid="tenant-reset-succeeded">
                            {t("configurationPackage.reset.succeeded")}
                        </Alert>
                    ) : phase === "failed" ? (
                        <Alert severity="error" data-testid="tenant-reset-failed">
                            {t(
                                failure?.locked === false
                                    ? "configurationPackage.reset.failedUnchanged"
                                    : "configurationPackage.reset.failed"
                            )}
                            {failure?.reason && (
                                <Box component="span" sx={{display: "block", mt: 1}}>
                                    {failure.reason}
                                </Box>
                            )}
                        </Alert>
                    ) : (
                        <Stack spacing={1.5}>
                            <Typography variant="body2">
                                {t("configurationPackage.reset.willDelete", {
                                    events: preview.election_events.length,
                                    rows: totalRows(preview.rows),
                                })}
                            </Typography>
                            <Typography variant="body2">
                                {preview.has_baseline
                                    ? t("configurationPackage.reset.keeps")
                                    : t("configurationPackage.reset.keepsNewTenant")}
                            </Typography>
                            {otherTenants.length > 0 && (
                                <Box data-testid="tenant-reset-other-tenants">
                                    <Typography variant="body2">
                                        {t("configurationPackage.reset.otherTenants")}
                                    </Typography>
                                    <Stack spacing={0.5} sx={{mt: 0.5}}>
                                        {otherTenants.map((tenant) => {
                                            const chosen = chosenIds.includes(tenant.id)
                                            return (
                                                <Box key={tenant.id}>
                                                    <FormControlLabel
                                                        data-testid={`tenant-reset-choose-${tenant.slug}`}
                                                        control={
                                                            <Checkbox
                                                                checked={chosen}
                                                                onChange={(e) =>
                                                                    choose(
                                                                        tenant.id,
                                                                        e.target.checked
                                                                    )
                                                                }
                                                            />
                                                        }
                                                        label={t(
                                                            "configurationPackage.reset.deleteTenant",
                                                            {
                                                                slug: tenant.slug,
                                                                events: tenant.election_events
                                                                    .length,
                                                                rows: tenant.rows,
                                                            }
                                                        )}
                                                    />
                                                    {tenant.refusals.length > 0 && (
                                                        <Typography
                                                            variant="caption"
                                                            color="text.secondary"
                                                            component="div"
                                                            sx={{ml: 4}}
                                                        >
                                                            {t(
                                                                "configurationPackage.reset.tenantRefusals",
                                                                {
                                                                    reasons: tenant.refusals
                                                                        .map(refusalText)
                                                                        .join("; "),
                                                                }
                                                            )}
                                                        </Typography>
                                                    )}
                                                </Box>
                                            )
                                        })}
                                    </Stack>
                                </Box>
                            )}
                            {tenantsToDelete.length > 0 && (
                                <Alert severity="warning" data-testid="tenant-reset-tenants">
                                    {t("configurationPackage.reset.deletesTenants", {
                                        count: tenantsToDelete.length,
                                    })}
                                </Alert>
                            )}
                            {blocking.length > 0 && (
                                <Alert severity="error" data-testid="tenant-reset-refusals">
                                    <Box component="ul" sx={{m: 0, pl: 2}}>
                                        {blocking.map((r, i) => (
                                            <li key={i}>
                                                {refusalText(r)}
                                                {refusalDetails(r)}
                                            </li>
                                        ))}
                                    </Box>
                                </Alert>
                            )}
                            {gold === "incomplete" ? (
                                <Alert
                                    severity="warning"
                                    data-testid="tenant-reset-gold-incomplete"
                                >
                                    {t("configurationPackage.reset.goldIncomplete")}
                                </Alert>
                            ) : (
                                <Alert severity="info" data-testid="tenant-reset-gold">
                                    {t("configurationPackage.reset.gold")}
                                </Alert>
                            )}
                            {ballotRefusal?.overridable && (
                                <TextField
                                    label={t("configurationPackage.reset.erasePhrase", {
                                        phrase: preview.erase_ballots_phrase,
                                    })}
                                    value={phrase}
                                    onChange={(e) => setPhrase(e.target.value)}
                                    autoComplete="off"
                                    fullWidth
                                    size="small"
                                    inputProps={{"data-testid": "tenant-reset-phrase"}}
                                />
                            )}
                            {tenantsToDelete.map((tenant) => (
                                <TextField
                                    key={tenant.id}
                                    label={t("configurationPackage.reset.deleteTenantLabel", {
                                        slug: tenant.slug,
                                    })}
                                    value={typedTenants[tenant.id] ?? ""}
                                    onChange={(e) =>
                                        setTypedTenants((typed) => ({
                                            ...typed,
                                            [tenant.id]: e.target.value,
                                        }))
                                    }
                                    autoComplete="off"
                                    fullWidth
                                    size="small"
                                    inputProps={{
                                        "data-testid": `tenant-reset-delete-${tenant.slug}`,
                                    }}
                                />
                            ))}
                            <TextField
                                label={t("configurationPackage.reset.confirmLabel", {
                                    phrase: preview.confirmation_phrase,
                                })}
                                value={confirmation}
                                onChange={(e) => setConfirmation(e.target.value)}
                                autoComplete="off"
                                fullWidth
                                size="small"
                                inputProps={{"data-testid": "tenant-reset-confirmation"}}
                            />
                            {error && (
                                <Alert severity="error" data-testid="tenant-reset-error">
                                    {error}
                                </Alert>
                            )}
                        </Stack>
                    )}
                </DialogContent>
                <DialogActions>
                    <Button
                        variant="secondary"
                        onClick={closeDialog}
                        disabled={phase === "submitting" || phase === "running"}
                    >
                        {phase === "succeeded" || phase === "failed" || phase === "unknown"
                            ? t("configurationPackage.reset.close")
                            : t("configurationPackage.reset.cancel")}
                    </Button>
                    {(phase === "idle" || phase === "submitting") && (
                        <Button
                            variant="solidWarning"
                            disabled={!canConfirm}
                            onClick={() => void submit()}
                            data-testid="tenant-reset-confirm"
                        >
                            {auth.isGoldUser()
                                ? t("configurationPackage.reset.confirm")
                                : t("configurationPackage.reset.confirmWithGold")}
                        </Button>
                    )}
                </DialogActions>
            </Dialog>
        </Paper>
    )
}
