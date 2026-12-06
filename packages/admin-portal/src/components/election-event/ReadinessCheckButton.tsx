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
    readinessFailure,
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

/**
 * The companion a signed package import created beside the official event:
 * its external id is derived from the configuration's, never chosen, and
 * never matched on a display name (sequent-core `election_config::companion`).
 */
const companionOf = (event: Event, options: TestedEvent[], suffix: string): TestedEvent | null => {
    if (!event.external_id) return null
    const externalId = `${event.external_id}${suffix}`
    return options.find((option) => option.external_id === externalId) ?? null
}

/** The final test imported together with the official event, if any. */
export const finalTestOf = (event: Event, options: TestedEvent[]): TestedEvent | null =>
    companionOf(event, options, FINAL_TEST_EXTERNAL_ID_SUFFIX)

/**
 * The peer a comparison starts from: the companion the import derived for
 * that pair, or none when no import derives it (an STL is never derived).
 * Only a default: the server still checks the pair it is given.
 */
export const linkedPeerOf = (
    comparison: ReadinessComparison,
    event: Event,
    options: TestedEvent[]
): TestedEvent | null => {
    switch (comparison) {
        case "production":
            return finalTestOf(event, options)
        case "rehearsal_official_ert":
            return companionOf(event, options, REHEARSAL_EXTERNAL_ID_SUFFIX)
        default:
            return null
    }
}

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
    // The elections the check would refuse; null while unknown (a failed
    // pre-flight never blocks the check, which refuses on its own).
    const [gaps, setGaps] = useState<IUnreachableElection[] | null>(null)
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
    const preselected = linkedPeerOf(comparison, event, options)
    const tested = chosen === undefined ? preselected : chosen
    const testedId = tested?.id ?? null

    useEffect(() => {
        setGaps(null)
        if (!testedId || testedId === event.id) return
        let current = true
        preflight({
            variables: {official_event_id: event.id, tested_event_id: testedId, preflight: true},
            context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
        })
            .then((response) => {
                if (current) setGaps(preflightGaps(response?.data?.readiness_check))
            })
            .catch(() => {
                /* Unknown: the check itself still refuses. */
            })
        return () => {
            current = false
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [event.id, testedId])
    const blocked = !!gaps?.length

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
                    {blocked && gaps && (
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
