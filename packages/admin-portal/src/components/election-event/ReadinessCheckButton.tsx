// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useEffect, useState} from "react"
import {
    Alert,
    Autocomplete,
    Box,
    Button,
    Chip,
    CircularProgress,
    Dialog,
    DialogActions,
    DialogContent,
    DialogTitle,
    List,
    ListItem,
    MenuItem,
    Stack,
    TextField,
    Typography,
} from "@mui/material"
import FactCheckOutlinedIcon from "@mui/icons-material/FactCheckOutlined"
import {useMutation, useQuery} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {useRefresh} from "react-admin"
import {downloadBlob} from "@sequentech/ui-core"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {IPermissions} from "@/types/keycloak"
import {
    GET_READINESS_EVENTS,
    READINESS_CHECK,
    READINESS_PREFLIGHT,
    READINESS_REHEARSAL,
} from "@/queries/ReadinessCheck"
import type {
    GetReadinessEventsQuery,
    GetReadinessEventsQueryVariables,
    ReadinessCheckMutationVariables,
    Sequent_Backend_Election_Event,
} from "@/gql/graphql"
import {
    liveReadinessChecks,
    readinessReport,
    READINESS_CHECK_KINDS,
    type IReadinessReport,
} from "@/services/readinessReport"
import {findingText} from "@/services/readinessFindings"
import {
    missingLabels,
    preflightGaps,
    preflightRoles,
    readinessFailure,
    type CompanionRole,
    type IPreflightRoles,
    type IUnreachableElection,
} from "@/services/readinessPreflight"
import {
    comparisonRoles,
    READINESS_COMPARISONS,
    rehearsalFindingText,
    rehearsalReport,
    type IRehearsalReport,
    type ReadinessComparison,
    type RehearsalComparison,
    type RehearsalVerdict,
} from "@/services/readinessRehearsal"

type Event = Pick<Sequent_Backend_Election_Event, "id" | "presentation" | "external_id">
type TestedEvent = GetReadinessEventsQuery["sequent_backend_election_event"][number]

/** The configuration's external id followed by this names its final test. */
export const FINAL_TEST_EXTERNAL_ID_SUFFIX = "-tfl"

/** The configuration's external id followed by this names its rehearsal (ERT). */
export const REHEARSAL_EXTERNAL_ID_SUFFIX = "-ert"

const SUFFIX_OF_ROLE: Record<CompanionRole, string> = {
    "final-test": FINAL_TEST_EXTERNAL_ID_SUFFIX,
    "ert": REHEARSAL_EXTERNAL_ID_SUFFIX,
}

/**
 * The companion role an external id suggests. Legacy evidence only: it may
 * suggest a peer or refuse one, never authorize one; the role the signed
 * package recorded (the pre-flight's) and the server's guards decide.
 */
export const suggestedRoleOf = (externalId?: string | null): CompanionRole | null => {
    if (externalId?.endsWith(FINAL_TEST_EXTERNAL_ID_SUFFIX)) return "final-test"
    if (externalId?.endsWith(REHEARSAL_EXTERNAL_ID_SUFFIX)) return "ert"
    return null
}

/** The peer a comparison starts from, or why none was chosen. */
export interface PeerSuggestion {
    peer: TestedEvent | null
    /** The derived external id more than one event carries, if any. */
    ambiguous: string | null
}

const NO_PEER: PeerSuggestion = {peer: null, ambiguous: null}

/**
 * The companion a signed package import created beside the official event:
 * its external id is derived from the configuration's, never chosen, and
 * never matched on a display name (sequent-core `election_config::companion`).
 * A companion has no companions of its own, and an external id more than
 * one event carries names none of them.
 */
const companionOf = (event: Event, options: TestedEvent[], role: CompanionRole): PeerSuggestion => {
    if (!event.external_id || suggestedRoleOf(event.external_id)) return NO_PEER
    const externalId = `${event.external_id}${SUFFIX_OF_ROLE[role]}`
    const matches = options.filter((option) => option.external_id === externalId)
    if (matches.length > 1) return {peer: null, ambiguous: externalId}
    return {peer: matches[0] ?? null, ambiguous: null}
}

/** The final test imported together with the official event, if any. */
export const finalTestOf = (event: Event, options: TestedEvent[]): TestedEvent | null =>
    companionOf(event, options, "final-test").peer

/**
 * The peer a comparison starts from: the companion the import derived for
 * that pair, or none when no import derives it (an STL is never derived).
 * Only a default: the server still checks the pair it is given.
 */
export const peerSuggestionOf = (
    comparison: ReadinessComparison,
    event: Event,
    options: TestedEvent[]
): PeerSuggestion => {
    switch (comparison) {
        case "production":
            return companionOf(event, options, "final-test")
        case "rehearsal_official_ert":
            return companionOf(event, options, "ert")
        default:
            return NO_PEER
    }
}

export const linkedPeerOf = (
    comparison: ReadinessComparison,
    event: Event,
    options: TestedEvent[]
): TestedEvent | null => peerSuggestionOf(comparison, event, options).peer

type Slot = ReturnType<typeof comparisonRoles>[number]

/**
 * The companion roles an event in each position of a comparison can never
 * have. A companion is never the official side and an ERT never the tested
 * side of the signed check (as harvest refuses); a final test is never a
 * rehearsal's ERT or STL, and an ERT never an STL.
 */
const REFUSED_ROLES: Record<Slot, CompanionRole[]> = {
    official: ["final-test", "ert"],
    tested: ["ert"],
    ert: ["final-test"],
    stl: ["final-test", "ert"],
}

const ROLE_KEY: Record<CompanionRole, string> = {
    "final-test": "readiness.peer.roles.finalTest",
    "ert": "readiness.peer.roles.ert",
}

/** Why one event of the pair can't take its position in the comparison. */
export interface PeerRefusal {
    side: "official" | "tested"
    slot: Slot
    role: CompanionRole
    /** The signed package's recorded role, or only the external id's suggestion. */
    source: "signed" | "external_id"
    externalId: string | null
}

/**
 * The first position of `comparison` an event of the pair can't take, by the
 * role its signed package recorded (`roles`, when known) or, failing closed,
 * the role its external id suggests. Neither ever allows a pair the server
 * refuses: its guards run on every check. A pair without known roles is
 * never run either (see `PreflightStatus`); this only says why one can't be.
 */
export const peerRefusalOf = (
    comparison: ReadinessComparison,
    event: Event,
    tested: TestedEvent | null,
    roles: IPreflightRoles | null
): PeerRefusal | null => {
    const [currentSlot, selectedSlot] = comparisonRoles(comparison)
    const sides = [
        {side: "official", slot: currentSlot, candidate: event, signed: roles?.official},
        {side: "tested", slot: selectedSlot, candidate: tested, signed: roles?.tested},
    ] as const
    for (const {side, slot, candidate, signed} of sides) {
        if (!candidate) continue
        const refused = REFUSED_ROLES[slot]
        if (signed && refused.includes(signed)) {
            return {side, slot, role: signed, source: "signed", externalId: null}
        }
        const suggested = suggestedRoleOf(candidate.external_id)
        if (suggested && refused.includes(suggested)) {
            return {
                side,
                slot,
                role: suggested,
                source: "external_id",
                externalId: candidate.external_id ?? null,
            }
        }
    }
    return null
}

/**
 * The pre-flight's answer about one tested event's pair: `resolved` once both
 * events' signed roles (null for an event no package made a companion) and
 * the elections out of reach are known; `failed` when the request failed or
 * its answer lacked either (an older server, roles it couldn't read).
 */
type PreflightAnswer =
    | {
          testedId: string
          status: "resolved"
          gaps: IUnreachableElection[]
          roles: IPreflightRoles
      }
    | {testedId: string; status: "failed"}

/** Where the current pair's pre-flight stands; only `resolved` may run. */
export type PreflightStatus = "pending" | "failed" | "resolved"

/** The server's own message for a check that could not be completed. */
const serverMessage = (errors: unknown): string | null => {
    if (!Array.isArray(errors)) return null
    const messages = errors
        .map((error) => (error && typeof error.message === "string" ? error.message : ""))
        .filter((message) => message.trim())
    return messages.length ? messages.join("; ") : null
}

const knownKind = (kind: string): boolean => READINESS_CHECK_KINDS.some((known) => known === kind)

const VERDICT_COLOR: Record<RehearsalVerdict, "success" | "error" | "warning"> = {
    consistent: "success",
    inconsistent: "error",
    not_verified: "warning",
}

/** A rehearsal is never shown as a green readiness pass. */
const VERDICT_SEVERITY: Record<RehearsalVerdict, "info" | "warning"> = {
    consistent: "info",
    inconsistent: "warning",
    not_verified: "warning",
}

export function ReadinessDialog({
    event,
    tenantId,
    onClose,
}: {
    event: Event
    tenantId: string
    onClose: () => void
}) {
    const {t, i18n} = useTranslation()
    const alias = useAliasRenderer()
    const refresh = useRefresh()
    // Undefined until an event is chosen for the current comparison: each starts
    // from the companion the import derived for its pair, if any.
    const [chosen, setTested] = useState<TestedEvent | null | undefined>(undefined)
    const [comparison, setComparison] = useState<ReadinessComparison>("production")
    const [report, setReport] = useState<IReadinessReport | null>(null)
    const [rehearsal, setRehearsal] = useState<IRehearsalReport | null>(null)
    const [pending, setPending] = useState(false)
    const [failure, setFailure] = useState<string | null>(null)
    const [failureDetail, setFailureDetail] = useState<string | null>(null)
    const {data, loading, error, refetch} = useQuery<
        GetReadinessEventsQuery,
        GetReadinessEventsQueryVariables
    >(GET_READINESS_EVENTS, {
        variables: {tenantId, officialEventId: event.id},
        context: {headers: {"x-hasura-role": IPermissions.ELECTION_EVENT_READ}},
        fetchPolicy: "network-only",
    })
    const [check] = useMutation<{readiness_check: unknown}, ReadinessCheckMutationVariables>(
        READINESS_CHECK
    )
    const [compare] = useMutation<
        {readiness_check: unknown},
        ReadinessCheckMutationVariables & {comparison: RehearsalComparison}
    >(READINESS_REHEARSAL)
    const [preflight] = useMutation<
        {readiness_check: unknown},
        ReadinessCheckMutationVariables & {preflight: boolean}
    >(READINESS_PREFLIGHT)
    // The pre-flight answer for one tested event: the elections the check
    // would refuse and both events' signed companion roles. Nothing runs
    // until it resolves for the current pair; a failed one is retried on
    // request (`attempt`). Only read for the event it was asked about.
    const [answer, setAnswer] = useState<PreflightAnswer | null>(null)
    const [attempt, setAttempt] = useState(0)
    const [currentRole, selectedRole] = comparisonRoles(comparison)
    const clearResult = () => {
        setReport(null)
        setRehearsal(null)
        setFailure(null)
        setFailureDetail(null)
    }
    const eventLabel = (option: TestedEvent) =>
        [
            alias(option),
            option.external_id,
            option.id,
            option.is_archived ? t("readiness.archived") : null,
        ]
            .filter(Boolean)
            .join(" · ")
    const collator = new Intl.Collator(i18n.language, {numeric: true, sensitivity: "base"})
    const options = (data?.sequent_backend_election_event ?? [])
        .filter((option) => option.id !== event.id)
        .sort(
            (left, right) =>
                collator.compare(alias(left), alias(right)) ||
                String(left.id).localeCompare(String(right.id))
        )
    const suggestion = peerSuggestionOf(comparison, event, options)
    const tested = chosen === undefined ? suggestion.peer : chosen
    const testedId = tested?.id ?? null

    useEffect(() => {
        setAnswer(null)
        if (!testedId || testedId === event.id) return
        let current = true
        // Unknown roles are never read as "not a companion": nothing runs.
        const failed = () => {
            if (current) setAnswer({testedId, status: "failed"})
        }
        preflight({
            variables: {official_event_id: event.id, tested_event_id: testedId, preflight: true},
            context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
        })
            .then((response) => {
                if (!current) return
                const value = response?.data?.readiness_check
                const gaps = preflightGaps(value)
                const roles = preflightRoles(value)
                if (response?.errors?.length || !gaps || !roles) return failed()
                setAnswer({testedId, status: "resolved", gaps, roles})
            })
            .catch(failed)
        return () => {
            current = false
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [event.id, testedId, attempt])
    // A late answer about an event no longer chosen is never read.
    const forTested = answer && answer.testedId === testedId ? answer : null
    const lookup: PreflightStatus = forTested?.status ?? "pending"
    const resolved = forTested?.status === "resolved" ? forTested : null
    const gaps = resolved?.gaps ?? null
    const refusal = peerRefusalOf(comparison, event, tested, resolved?.roles ?? null)
    const outOfReach = !!gaps?.length
    // The signed roles of the current pair decide, in every mode: an event
    // whose role is still unknown never runs, whatever its external id.
    const blocked = !resolved || outOfReach || !!refusal

    /** A refusal before any write never suggests evidence was recorded. */
    const fail = (errors: unknown) => {
        const failure = readinessFailure(errors)
        if (failure.kind === "labels") {
            const labels = failure.labels.length ? failure.labels : gaps ? missingLabels(gaps) : []
            setFailure(
                labels.length
                    ? t("readiness.labels.refused", {labels: labels.join(", ")})
                    : t("readiness.labels.refusedUnnamed")
            )
            setFailureDetail(null)
            return
        }
        setFailure(t(failure.kind === "refused" ? "readiness.refused" : "readiness.error"))
        setFailureDetail(serverMessage(errors))
    }

    const run = async () => {
        if (!tested || tested.id === event.id || pending || loading || error || blocked) return
        setPending(true)
        clearResult()
        try {
            if (comparison !== "production") {
                // Read-only: nothing is recorded, so nothing needs refreshing.
                const response = await compare({
                    variables: {
                        official_event_id: event.id,
                        tested_event_id: tested.id,
                        comparison,
                    },
                    context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
                })
                const result = rehearsalReport(
                    response.data?.readiness_check,
                    comparison,
                    event.id,
                    tested.id
                )
                if (response.errors?.length || !result) {
                    fail(response.errors)
                    return
                }
                setRehearsal(result)
                return
            }
            const response = await check({
                variables: {official_event_id: event.id, tested_event_id: tested.id},
                context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
            })
            const result = readinessReport(response.data?.readiness_check, event.id, tested.id)
            if (response.errors?.length || !result) {
                fail(response.errors)
                return
            }
            setReport(result)
            if (result.passed) refresh()
        } catch (error) {
            fail((error as {graphQLErrors?: unknown})?.graphQLErrors)
        } finally {
            setPending(false)
        }
    }
    const download = async () => {
        const saved = report ?? rehearsal
        if (!saved) return
        try {
            await downloadBlob(
                new Blob([JSON.stringify(saved, null, 2)], {type: "application/json"}),
                rehearsal
                    ? `readiness-${rehearsal.comparison}-${event.id}.json`
                    : `readiness-${event.id}.json`
            )
        } catch {
            setFailure(t("readiness.downloadError"))
        }
    }
    const retryEvents = async () => {
        try {
            await refetch()
        } catch {
            /* The query's error state supplies the retry message. */
        }
    }

    return (
        <Dialog
            open
            fullWidth
            maxWidth="md"
            onClose={pending ? undefined : onClose}
            aria-labelledby="readiness-title"
        >
            <DialogTitle id="readiness-title">{t("readiness.title")}</DialogTitle>
            <DialogContent dividers>
                <Stack spacing={2}>
                    <Typography>{t("readiness.description")}</Typography>
                    <TextField
                        select
                        label={t("readiness.rehearsal.label")}
                        value={comparison}
                        disabled={pending}
                        onChange={(change) => {
                            setComparison(change.target.value as ReadinessComparison)
                            // A peer chosen for one pair is never another pair's.
                            setTested(undefined)
                            clearResult()
                        }}
                    >
                        {READINESS_COMPARISONS.map((mode) => (
                            <MenuItem key={mode} value={mode}>
                                {t(`readiness.rehearsal.modes.${mode}`)}
                            </MenuItem>
                        ))}
                    </TextField>
                    {comparison !== "production" && (
                        <Alert severity="info">{t("readiness.rehearsal.readOnly")}</Alert>
                    )}
                    <Box sx={{overflowWrap: "anywhere"}}>
                        <Typography variant="subtitle2" component="p">
                            {comparison === "production"
                                ? t("logsScreen.readiness.fields.official")
                                : t(`readiness.rehearsal.roles.${currentRole}`)}
                        </Typography>
                        <Typography>{alias(event)}</Typography>
                        {event.external_id && (
                            <Typography variant="body2">{event.external_id}</Typography>
                        )}
                        <Typography variant="body2">{event.id}</Typography>
                    </Box>
                    <Autocomplete
                        options={options}
                        value={tested}
                        loading={loading}
                        disabled={pending || loading || !!error}
                        isOptionEqualToValue={(left, right) => left.id === right.id}
                        getOptionLabel={eventLabel}
                        onChange={(_event, value) => {
                            setTested(value)
                            clearResult()
                        }}
                        noOptionsText={t("readiness.noEvents")}
                        loadingText={t("common.label.loadingData")}
                        renderInput={(params) => (
                            <TextField
                                {...params}
                                label={
                                    comparison === "production"
                                        ? t("readiness.testedEvent")
                                        : t(`readiness.rehearsal.roles.${selectedRole}`)
                                }
                            />
                        )}
                        renderOption={(props, option) => (
                            <li {...props} key={option.id}>
                                <Typography sx={{overflowWrap: "anywhere"}}>
                                    {eventLabel(option)}
                                </Typography>
                            </li>
                        )}
                    />
                    {error && (
                        <Alert
                            severity="error"
                            action={<Button onClick={retryEvents}>{t("readiness.retry")}</Button>}
                        >
                            {t("readiness.eventsError")}
                        </Alert>
                    )}
                    {!tested && suggestion.ambiguous && (
                        <Alert severity="info">
                            {t("readiness.peer.ambiguous", {externalId: suggestion.ambiguous})}
                        </Alert>
                    )}
                    {refusal && (
                        <Alert severity="warning" role="alert">
                            {t("readiness.peer.refused", {
                                event:
                                    refusal.side === "tested" && tested
                                        ? alias(tested)
                                        : alias(event),
                                slot: t(`readiness.eventRoles.${refusal.slot}`),
                                reason:
                                    refusal.source === "signed"
                                        ? t("readiness.peer.signed", {
                                              role: t(ROLE_KEY[refusal.role]),
                                          })
                                        : t("readiness.peer.externalId", {
                                              externalId: refusal.externalId,
                                              role: t(ROLE_KEY[refusal.role]),
                                          }),
                            })}
                        </Alert>
                    )}
                    {tested && !refusal && lookup === "pending" && (
                        <Alert severity="info">{t("readiness.peer.pending")}</Alert>
                    )}
                    {tested && !refusal && lookup === "failed" && (
                        <Alert
                            severity="warning"
                            role="alert"
                            action={
                                <Button onClick={() => setAttempt((count) => count + 1)}>
                                    {t("readiness.retry")}
                                </Button>
                            }
                        >
                            {t("readiness.peer.unresolved")}
                        </Alert>
                    )}
                    {outOfReach && gaps && (
                        <Alert severity="warning" role="alert">
                            <Typography>
                                {t("readiness.labels.preflight", {
                                    labels: missingLabels(gaps).join(", "),
                                })}
                            </Typography>
                            <Box
                                component="ul"
                                aria-label={t("readiness.labels.list")}
                                sx={{m: 0, pl: 2, overflowWrap: "anywhere"}}
                            >
                                {gaps.map((gap) => (
                                    <Typography
                                        component="li"
                                        variant="body2"
                                        key={`${gap.event}:${gap.election_id}`}
                                    >
                                        {t("readiness.labels.election", {
                                            election:
                                                (gap.presentation
                                                    ? alias({presentation: gap.presentation})
                                                    : "") ||
                                                gap.external_id ||
                                                gap.election_id,
                                            event:
                                                gap.event === "official"
                                                    ? alias(event)
                                                    : tested
                                                      ? alias(tested)
                                                      : gap.event_id,
                                            label: gap.permission_label,
                                        })}
                                    </Typography>
                                ))}
                            </Box>
                            <Typography variant="body2">
                                {t("readiness.labels.fix", {
                                    labels: missingLabels(gaps).join(", "),
                                })}
                            </Typography>
                        </Alert>
                    )}
                    {failure && (
                        <Alert severity="error">
                            <Typography>{failure}</Typography>
                            {failureDetail && (
                                <Typography variant="body2" sx={{overflowWrap: "anywhere"}}>
                                    {failureDetail}
                                </Typography>
                            )}
                        </Alert>
                    )}
                    {pending && (
                        <Stack direction="row" spacing={1} alignItems="center" role="status">
                            <CircularProgress size={20} aria-label={t("readiness.running")} />
                            <Typography>{t("readiness.running")}</Typography>
                        </Stack>
                    )}
                    {report && (
                        <>
                            <Alert severity={report.passed ? "success" : "warning"}>
                                {t(report.passed ? "readiness.success" : "readiness.failed")}
                            </Alert>
                            <Typography>
                                {t("logsScreen.readiness.fields.checked_at")}: {report.checked_at}
                            </Typography>
                            <List disablePadding aria-label={t("readiness.results")}>
                                {liveReadinessChecks(report).map((check) => (
                                    <ListItem
                                        key={check.kind}
                                        disableGutters
                                        sx={{gap: 1, alignItems: "flex-start"}}
                                    >
                                        <Chip
                                            size="small"
                                            sx={{flexShrink: 0}}
                                            color={check.passed ? "success" : "error"}
                                            label={t(
                                                check.passed
                                                    ? "logsScreen.readiness.passed"
                                                    : "logsScreen.readiness.failed"
                                            )}
                                        />
                                        <Box sx={{minWidth: 0, overflowWrap: "anywhere"}}>
                                            <Typography sx={{m: 0}}>
                                                {knownKind(check.kind)
                                                    ? t(`logsScreen.readiness.checks.${check.kind}`)
                                                    : check.message}
                                            </Typography>
                                            {knownKind(check.kind) && (
                                                <Typography
                                                    variant="body2"
                                                    color="text.secondary"
                                                    sx={{m: 0}}
                                                >
                                                    {t("readiness.condition")}:{" "}
                                                    <span>{check.message}</span>
                                                </Typography>
                                            )}
                                            {!check.passed &&
                                                (check.findings?.length ? (
                                                    <Box
                                                        component="ul"
                                                        aria-label={t("readiness.reasons")}
                                                        sx={{m: 0, pl: 2}}
                                                    >
                                                        {check.findings.map((finding, index) => (
                                                            <Typography
                                                                component="li"
                                                                variant="body2"
                                                                key={index}
                                                            >
                                                                {findingText(t, finding)}
                                                            </Typography>
                                                        ))}
                                                    </Box>
                                                ) : (
                                                    <Typography variant="body2" sx={{m: 0}}>
                                                        {t("readiness.noDetail")}
                                                    </Typography>
                                                ))}
                                        </Box>
                                    </ListItem>
                                ))}
                            </List>
                            {report.log_entry_id && (
                                <Box sx={{overflowWrap: "anywhere"}}>
                                    <Typography variant="subtitle2" component="p">
                                        {t("logsScreen.readiness.fields.log_entry_id")}
                                    </Typography>
                                    <Typography>{report.log_entry_id}</Typography>
                                </Box>
                            )}
                            <Typography variant="body2">{t("readiness.snapshot")}</Typography>
                        </>
                    )}
                    {rehearsal && (
                        <>
                            <Alert severity={VERDICT_SEVERITY[rehearsal.verdict]}>
                                {t(`readiness.rehearsal.verdicts.${rehearsal.verdict}`)}
                            </Alert>
                            <Typography>
                                {t("logsScreen.readiness.fields.checked_at")}:{" "}
                                {rehearsal.checked_at}
                            </Typography>
                            <List disablePadding aria-label={t("readiness.results")}>
                                {rehearsal.checks.map((check) => (
                                    <ListItem
                                        key={check.kind}
                                        disableGutters
                                        sx={{gap: 1, alignItems: "flex-start"}}
                                    >
                                        <Chip
                                            size="small"
                                            sx={{flexShrink: 0}}
                                            color={VERDICT_COLOR[check.verdict]}
                                            label={t(`readiness.rehearsal.chips.${check.verdict}`)}
                                        />
                                        <Box sx={{minWidth: 0, overflowWrap: "anywhere"}}>
                                            <Typography sx={{m: 0}}>
                                                {t(`readiness.rehearsal.checks.${check.kind}`)}
                                            </Typography>
                                            <Typography
                                                variant="body2"
                                                color="text.secondary"
                                                sx={{m: 0}}
                                            >
                                                {t("readiness.condition")}:{" "}
                                                <span>{check.message}</span>
                                            </Typography>
                                            {!!check.findings?.length && (
                                                <Box
                                                    component="ul"
                                                    aria-label={t("readiness.reasons")}
                                                    sx={{m: 0, pl: 2}}
                                                >
                                                    {check.findings.map((finding, index) => (
                                                        <Typography
                                                            component="li"
                                                            variant="body2"
                                                            key={index}
                                                        >
                                                            {rehearsalFindingText(t, finding)}
                                                        </Typography>
                                                    ))}
                                                </Box>
                                            )}
                                        </Box>
                                    </ListItem>
                                ))}
                            </List>
                            <Typography variant="body2">{t("readiness.snapshot")}</Typography>
                        </>
                    )}
                </Stack>
            </DialogContent>
            <DialogActions sx={{flexWrap: "wrap", gap: 1}}>
                <Button disabled={pending} onClick={onClose}>
                    {t("readiness.close")}
                </Button>
                {(report || rehearsal) && (
                    <Button onClick={download}>{t("readiness.download")}</Button>
                )}
                <Button
                    variant="contained"
                    disabled={!tested || pending || loading || !!error || blocked}
                    onClick={run}
                >
                    {t(pending ? "readiness.running" : "readiness.run")}
                </Button>
            </DialogActions>
        </Dialog>
    )
}

/** The server checks both events' access and signs only a pass. */
export function ReadinessCheckButton({event}: {event: Event}) {
    const auth = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const {t} = useTranslation()
    const [open, setOpen] = useState(false)
    if (!tenantId || !auth.isAuthorized(true, tenantId, IPermissions.READINESS_CHECK)) return null
    return (
        <>
            <Button
                variant="text"
                size="small"
                startIcon={<FactCheckOutlinedIcon />}
                onClick={() => setOpen(true)}
            >
                {t("readiness.action")}
            </Button>
            {open && (
                <ReadinessDialog
                    key={`${tenantId}:${event.id}`}
                    event={event}
                    tenantId={tenantId}
                    onClose={() => setOpen(false)}
                />
            )}
        </>
    )
}
