// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useState} from "react"
import {
    Alert,
    Box,
    Button,
    Dialog,
    DialogActions,
    DialogContent,
    DialogTitle,
    LinearProgress,
    MenuItem,
    Stack,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TablePagination,
    TableRow,
    TextField,
    ToggleButton,
    ToggleButtonGroup,
    Typography,
    useMediaQuery,
    useTheme,
} from "@mui/material"
import {useMutation, useQuery} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {IPermissions} from "@/types/keycloak"
import {useTimeZoneService} from "@/components/timezones/timeZoneService"
import {MONITORING_LIST_HELPDESK_ISSUES} from "@/queries/MonitoringListHelpdeskIssues"
import {MONITORING_RECORD_HELPDESK_ISSUES} from "@/queries/MonitoringRecordHelpdeskIssues"
import {MONITORING_SET_HELPDESK_ISSUE_STATUS} from "@/queries/MonitoringSetHelpdeskIssueStatus"
import {
    EHelpdeskIssueFilter,
    EHelpdeskIssueStatus,
    HELPDESK_CATEGORY_MAX_LENGTH,
    HELPDESK_PAGE_SIZE,
    type MonitoringHelpdeskIssue,
    type MonitoringListHelpdeskIssuesQuery,
    type MonitoringListHelpdeskIssuesVariables,
    type MonitoringPostOption,
    type MonitoringRecordHelpdeskIssuesMutation,
    type MonitoringRecordHelpdeskIssuesVariables,
    type MonitoringScopeOption,
    type MonitoringSetHelpdeskIssueStatusMutation,
    type MonitoringSetHelpdeskIssueStatusVariables,
} from "./types"
import {monitoringErrorMessage} from "./lib/errors"
import {UNDEFINED_VALUE, formatDateTime, formatInteger} from "./lib/format"
import {
    emptyHelpdeskIssueForm,
    helpdeskFailure,
    helpdeskIssueInput,
    helpdeskNextStatuses,
    helpdeskStatusFilter,
    isHelpdeskCategoryValid,
} from "./lib/helpdesk"
import {humaniseCode} from "./lib/notices"

export interface MonitoringHelpdeskDialogProps {
    open: boolean
    onClose: () => void
    electionEventId: string
    /** An election's page: its Post's issues only. */
    electionId?: string | null
    /** The Posts the viewer may see, as get-dashboard offers them. */
    posts: MonitoringPostOption[]
    regions: MonitoringScopeOption[]
    /** The Post the dashboard is pinned to, which every issue logged here is of. */
    pinnedPost?: string | null
    /** The event's primary time zone, which the times are shown in. */
    timeZone: string
    /** How often the dashboard counts, which is when its figures take a change in. */
    refreshMs: number
}

/** Hasura grants the helpdesk actions to this role. */
const HELPDESK_CONTEXT = {headers: {"x-hasura-role": IPermissions.MONITORING_HELPDESK_WRITE}}

const FILTERS = Object.values(EHelpdeskIssueFilter)
const STATUSES = Object.values(EHelpdeskIssueStatus)

/** The button that moves an issue to a status. */
const STATUS_ACTIONS: Record<EHelpdeskIssueStatus, string> = {
    [EHelpdeskIssueStatus.OPEN]: "monitoring.helpdesk.actions.reopen",
    [EHelpdeskIssueStatus.IN_PROGRESS]: "monitoring.helpdesk.actions.markInProgress",
    [EHelpdeskIssueStatus.RESOLVED]: "monitoring.helpdesk.actions.markResolved",
}

/** The dialog's content, mounted while it is open: each opening starts afresh. */
function HelpdeskIssues({
    electionEventId,
    electionId,
    posts,
    regions,
    pinnedPost,
    timeZone,
    refreshMs,
}: MonitoringHelpdeskDialogProps) {
    const {t, i18n} = useTranslation()
    const service = useTimeZoneService()
    const [filter, setFilter] = useState(EHelpdeskIssueFilter.ALL)
    const [page, setPage] = useState(0)
    const [form, setForm] = useState(() => emptyHelpdeskIssueForm(posts, pinnedPost))
    const [busy, setBusy] = useState(false)
    const [failure, setFailure] = useState<string | undefined>()
    const [saved, setSaved] = useState(false)

    const {data, previousData, loading, error, refetch} = useQuery<
        MonitoringListHelpdeskIssuesQuery,
        MonitoringListHelpdeskIssuesVariables
    >(MONITORING_LIST_HELPDESK_ISSUES, {
        variables: {
            electionEventId,
            electionId: electionId ?? null,
            status: helpdeskStatusFilter(filter),
            limit: HELPDESK_PAGE_SIZE,
            offset: page * HELPDESK_PAGE_SIZE,
        },
        context: HELPDESK_CONTEXT,
        fetchPolicy: "network-only",
        notifyOnNetworkStatusChange: true,
    })
    const [recordIssues] = useMutation<
        MonitoringRecordHelpdeskIssuesMutation,
        MonitoringRecordHelpdeskIssuesVariables
    >(MONITORING_RECORD_HELPDESK_ISSUES, {context: HELPDESK_CONTEXT})
    const [setIssueStatus] = useMutation<
        MonitoringSetHelpdeskIssueStatusMutation,
        MonitoringSetHelpdeskIssueStatusVariables
    >(MONITORING_SET_HELPDESK_ISSUE_STATUS, {context: HELPDESK_CONTEXT})

    const list = (data ?? previousData)?.monitoringListHelpdeskIssues
    const lastPage = list ? Math.max(0, Math.ceil(list.total / HELPDESK_PAGE_SIZE) - 1) : 0
    useEffect(() => {
        // A change can leave fewer pages: the last one there is, never an empty one.
        if (list && page > lastPage) setPage(lastPage)
    }, [list, page, lastPage])

    const valid = isHelpdeskCategoryValid(form.category)

    /** The list again, from the given page; new variables fetch it by themselves. */
    const reload = (fromPage: number) => {
        if (fromPage !== page) setPage(fromPage)
        else void refetch().catch(() => undefined)
    }

    const change = async (request: () => Promise<unknown>): Promise<boolean> => {
        setBusy(true)
        setFailure(undefined)
        setSaved(false)
        try {
            await request()
        } catch (refused) {
            setFailure(helpdeskFailure(refused, t))
            return false
        } finally {
            setBusy(false)
        }
        setSaved(true)
        return true
    }

    const log = async () => {
        if (!valid || busy) return
        const issue = helpdeskIssueInput(form)
        if (await change(() => recordIssues({variables: {electionEventId, issues: [issue]}}))) {
            setForm(emptyHelpdeskIssueForm(posts, pinnedPost))
            reload(0)
        }
    }

    const moveTo = async (issue: MonitoringHelpdeskIssue, status: EHelpdeskIssueStatus) => {
        if (busy) return
        if (
            await change(() =>
                setIssueStatus({variables: {electionEventId, issueId: issue.id, status}})
            )
        ) {
            reload(page)
        }
    }

    const choosePost = (postId: string) => {
        const region = posts.find((post) => post.key === postId)?.region
        setForm((current) => ({...current, postId, region: region ?? current.region}))
    }

    const postLabel = (issue: MonitoringHelpdeskIssue) =>
        issue.post ||
        posts.find((post) => post.key === issue.post_id)?.label ||
        issue.post_id ||
        UNDEFINED_VALUE
    const regionLabel = (key?: string | null) =>
        key ? (regions.find((region) => region.key === key)?.label ?? key) : UNDEFINED_VALUE
    const statusLabel = (status: string) =>
        t(`monitoring.helpdesk.status.${status}`, {defaultValue: humaniseCode(status)})

    return (
        <Stack spacing={3}>
            {saved ? (
                <Alert severity="success" onClose={() => setSaved(false)}>
                    {t("monitoring.helpdesk.saved", {seconds: Math.round(refreshMs / 1000)})}
                </Alert>
            ) : null}
            {failure ? (
                <Alert severity="error" onClose={() => setFailure(undefined)}>
                    {failure}
                </Alert>
            ) : null}
            <Stack component="section" spacing={2} aria-labelledby="monitoring-helpdesk-log">
                <Typography id="monitoring-helpdesk-log" variant="subtitle1" component="h3">
                    {t("monitoring.helpdesk.log.title")}
                </Typography>
                <Stack direction={{xs: "column", md: "row"}} spacing={2}>
                    <TextField
                        select
                        id="monitoring-helpdesk-post"
                        label={t("monitoring.helpdesk.log.post")}
                        value={form.postId}
                        onChange={(event) => choosePost(event.target.value)}
                        disabled={Boolean(pinnedPost)}
                        sx={{minWidth: 180}}
                    >
                        <MenuItem value="">{t("monitoring.helpdesk.log.none")}</MenuItem>
                        {posts.map((post) => (
                            <MenuItem key={post.key} value={post.key}>
                                {post.label}
                            </MenuItem>
                        ))}
                    </TextField>
                    {regions.length ? (
                        <TextField
                            select
                            id="monitoring-helpdesk-region"
                            label={t("monitoring.helpdesk.log.region")}
                            value={form.region}
                            onChange={(event) =>
                                setForm((current) => ({...current, region: event.target.value}))
                            }
                            sx={{minWidth: 160}}
                        >
                            <MenuItem value="">{t("monitoring.helpdesk.log.none")}</MenuItem>
                            {regions.map((region) => (
                                <MenuItem key={region.key} value={region.key}>
                                    {region.label}
                                </MenuItem>
                            ))}
                        </TextField>
                    ) : null}
                    <TextField
                        select
                        id="monitoring-helpdesk-status"
                        label={t("monitoring.helpdesk.log.status")}
                        value={form.status}
                        onChange={(event) =>
                            setForm((current) => ({
                                ...current,
                                status: event.target.value as EHelpdeskIssueStatus,
                            }))
                        }
                        sx={{minWidth: 160}}
                    >
                        {STATUSES.map((status) => (
                            <MenuItem key={status} value={status}>
                                {statusLabel(status)}
                            </MenuItem>
                        ))}
                    </TextField>
                </Stack>
                <Stack direction={{xs: "column", md: "row"}} spacing={2}>
                    <TextField
                        id="monitoring-helpdesk-category"
                        label={t("monitoring.helpdesk.log.category")}
                        value={form.category}
                        onChange={(event) =>
                            setForm((current) => ({...current, category: event.target.value}))
                        }
                        required
                        helperText={t("monitoring.helpdesk.log.categoryHelp", {
                            max: HELPDESK_CATEGORY_MAX_LENGTH,
                        })}
                        slotProps={{htmlInput: {maxLength: HELPDESK_CATEGORY_MAX_LENGTH}}}
                        sx={{flexGrow: 1}}
                    />
                    <TextField
                        id="monitoring-helpdesk-reference"
                        label={t("monitoring.helpdesk.log.reference")}
                        value={form.reference}
                        onChange={(event) =>
                            setForm((current) => ({...current, reference: event.target.value}))
                        }
                        helperText={t("monitoring.helpdesk.log.referenceHelp")}
                        sx={{flexGrow: 1}}
                    />
                </Stack>
                <Box>
                    <Button
                        variant="contained"
                        onClick={() => void log()}
                        disabled={!valid || busy}
                    >
                        {t("monitoring.helpdesk.log.submit")}
                    </Button>
                </Box>
            </Stack>
            <Stack component="section" spacing={1} aria-labelledby="monitoring-helpdesk-list">
                <Stack
                    direction={{xs: "column", sm: "row"}}
                    spacing={1}
                    alignItems={{xs: "flex-start", sm: "center"}}
                    justifyContent="space-between"
                >
                    <Typography id="monitoring-helpdesk-list" variant="subtitle1" component="h3">
                        {t("monitoring.helpdesk.list.title")}
                    </Typography>
                    <ToggleButtonGroup
                        exclusive
                        size="small"
                        value={filter}
                        aria-label={t("monitoring.helpdesk.list.filter")}
                        onChange={(_event, value: EHelpdeskIssueFilter | null) => {
                            if (!value) return
                            setFilter(value)
                            setPage(0)
                        }}
                    >
                        {FILTERS.map((option) => (
                            <ToggleButton key={option} value={option}>
                                {t(`monitoring.helpdesk.list.${option}`)}
                            </ToggleButton>
                        ))}
                    </ToggleButtonGroup>
                </Stack>
                {loading ? (
                    <LinearProgress aria-label={t("monitoring.helpdesk.list.loading")} />
                ) : null}
                {error && !loading ? (
                    <Alert
                        severity="error"
                        action={
                            <Button
                                color="inherit"
                                size="small"
                                onClick={() => void refetch().catch(() => undefined)}
                            >
                                {t("monitoring.retry")}
                            </Button>
                        }
                    >
                        {`${t("monitoring.helpdesk.list.failed")} ${t(monitoringErrorMessage(error))}`}
                    </Alert>
                ) : null}
                {list && !list.issues.length ? (
                    <Typography color="text.secondary">
                        {t("monitoring.helpdesk.list.empty")}
                    </Typography>
                ) : null}
                {list?.issues.length ? (
                    <Box sx={{overflowX: "auto"}}>
                        <Table size="small" aria-labelledby="monitoring-helpdesk-list">
                            <TableHead>
                                <TableRow>
                                    <TableCell>
                                        {t("monitoring.helpdesk.columns.reference")}
                                    </TableCell>
                                    <TableCell>{t("monitoring.helpdesk.columns.post")}</TableCell>
                                    <TableCell>{t("monitoring.helpdesk.columns.region")}</TableCell>
                                    <TableCell>
                                        {t("monitoring.helpdesk.columns.category")}
                                    </TableCell>
                                    <TableCell>{t("monitoring.helpdesk.columns.status")}</TableCell>
                                    <TableCell>
                                        {t("monitoring.helpdesk.columns.reported")}
                                    </TableCell>
                                    <TableCell>
                                        {t("monitoring.helpdesk.columns.resolved")}
                                    </TableCell>
                                    <TableCell>
                                        {t("monitoring.helpdesk.columns.actions")}
                                    </TableCell>
                                </TableRow>
                            </TableHead>
                            <TableBody>
                                {list.issues.map((issue) => (
                                    <TableRow key={issue.id}>
                                        <TableCell>
                                            {issue.external_id || UNDEFINED_VALUE}
                                        </TableCell>
                                        <TableCell>{postLabel(issue)}</TableCell>
                                        <TableCell>{regionLabel(issue.region)}</TableCell>
                                        <TableCell
                                            component="th"
                                            scope="row"
                                            sx={{overflowWrap: "anywhere", minWidth: 160}}
                                        >
                                            {issue.category}
                                        </TableCell>
                                        <TableCell>{statusLabel(issue.status)}</TableCell>
                                        <TableCell sx={{whiteSpace: "nowrap"}}>
                                            {formatDateTime(
                                                issue.reported_at,
                                                timeZone,
                                                i18n.language
                                            )}
                                        </TableCell>
                                        <TableCell sx={{whiteSpace: "nowrap"}}>
                                            {formatDateTime(
                                                issue.resolved_at,
                                                timeZone,
                                                i18n.language
                                            )}
                                        </TableCell>
                                        <TableCell>
                                            <Stack direction="row" spacing={1}>
                                                {helpdeskNextStatuses(issue.status).map(
                                                    (status) => (
                                                        <Button
                                                            key={status}
                                                            size="small"
                                                            disabled={busy}
                                                            onClick={() =>
                                                                void moveTo(issue, status)
                                                            }
                                                            sx={{whiteSpace: "nowrap"}}
                                                        >
                                                            {t(STATUS_ACTIONS[status])}
                                                        </Button>
                                                    )
                                                )}
                                            </Stack>
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    </Box>
                ) : null}
                {list && list.total > HELPDESK_PAGE_SIZE ? (
                    <TablePagination
                        component="div"
                        count={list.total}
                        page={Math.min(page, lastPage)}
                        rowsPerPage={HELPDESK_PAGE_SIZE}
                        rowsPerPageOptions={[]}
                        onPageChange={(_event, next) => setPage(next)}
                        showFirstButton
                        showLastButton
                        labelDisplayedRows={({from, to, count}) =>
                            t("monitoring.dataTable.shownRows", {
                                from: formatInteger(from, i18n.language),
                                to: formatInteger(to, i18n.language),
                                total: formatInteger(count, i18n.language),
                            })
                        }
                        getItemAriaLabel={(type) => t(`monitoring.dataTable.${type}Page`)}
                    />
                ) : null}
                <Typography variant="caption" color="text.secondary">
                    {t("monitoring.helpdesk.timeZone", {
                        timeZone: service.zoneLabel(timeZone, service.text),
                    })}
                </Typography>
            </Stack>
        </Stack>
    )
}

/**
 * Helpdesk issues recorded in Step until a helpdesk system is connected: the
 * event's issues, newest first, a form to log one, and each one's status. The
 * dashboard's figures take a change in on its next count.
 */
export function MonitoringHelpdeskDialog(props: MonitoringHelpdeskDialogProps) {
    const {open, onClose} = props
    const {t} = useTranslation()
    const theme = useTheme()
    const fullScreen = useMediaQuery(theme.breakpoints.down("sm"))
    return (
        <Dialog
            open={open}
            onClose={onClose}
            maxWidth="lg"
            fullWidth
            fullScreen={fullScreen}
            aria-labelledby="monitoring-helpdesk-title"
        >
            <DialogTitle id="monitoring-helpdesk-title">
                {t("monitoring.helpdesk.title")}
            </DialogTitle>
            <DialogContent dividers>
                <HelpdeskIssues {...props} />
            </DialogContent>
            <DialogActions>
                <Button onClick={onClose}>{t("monitoring.helpdesk.close")}</Button>
            </DialogActions>
        </Dialog>
    )
}
