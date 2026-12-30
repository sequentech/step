// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import {useApolloClient, useQuery} from "@apollo/client"
import {useGetList, useNotify} from "react-admin"
import {useTranslation} from "react-i18next"
import {
    Alert,
    Box,
    Button,
    CircularProgress,
    MenuItem,
    Paper,
    TextField,
    Typography,
} from "@mui/material"
import DownloadIcon from "@mui/icons-material/Download"
import RefreshIcon from "@mui/icons-material/Refresh"
import ReplayIcon from "@mui/icons-material/Replay"
import {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {GET_VOTE_NOTIFICATION_STATUS} from "@/queries/GetVoteNotificationStatus"
import {GET_VOTE_NOTIFICATION_RECONCILIATION} from "@/queries/GetVoteNotificationReconciliation"
import {downloadTextFile, JWS_MIME_TYPE, VOTE_NOTIFICATION_REQUEST_CONTEXT} from "./browserFiles"
import {
    IGetVoteNotificationReconciliationResult,
    IGetVoteNotificationStatusResult,
    IVoteNotificationStatus,
} from "./types"
import {
    hasUnsentNotifications,
    ResendVoteNotificationsDialog,
} from "./ResendVoteNotificationsDialog"
import {reconciliationFileName} from "./voteNotificationSettings"
import {VoteNotificationSection} from "./VoteNotificationSection"

const ELECTION_EVENT_RESOURCE = "sequent_backend_election_event"
const MAX_ELECTION_EVENTS = 1000

type StatusCount = keyof Omit<IVoteNotificationStatus, "oldest_pending">

const STATUS_COUNTS: Array<{field: StatusCount; label: string; color: string}> = [
    {field: "pending", label: "pending", color: "warning.main"},
    {field: "delivered", label: "delivered", color: "success.main"},
    {field: "failed", label: "failed", color: "error.main"},
    {field: "expired", label: "expired", color: "error.main"},
    {field: "not_due", label: "notDue", color: "text.primary"},
    {field: "off", label: "off", color: "text.primary"},
]

const errorMessage = (error: unknown): string =>
    error instanceof Error ? error.message : String(error)

interface VoteNotificationStatusPanelProps {
    tenantId: string
}

export const VoteNotificationStatusPanel: React.FC<VoteNotificationStatusPanelProps> = ({
    tenantId,
}) => {
    const {t} = useTranslation()
    const notify = useNotify()
    const client = useApolloClient()
    const aliasRenderer = useAliasRenderer()
    const [electionEventId, setElectionEventId] = useState("")
    const [downloading, setDownloading] = useState(false)
    const [resending, setResending] = useState(false)

    const {
        data: electionEvents,
        isLoading: loadingEvents,
        error: eventsError,
    } = useGetList<Sequent_Backend_Election_Event>(ELECTION_EVENT_RESOURCE, {
        filter: {tenant_id: tenantId},
        pagination: {page: 1, perPage: MAX_ELECTION_EVENTS},
        sort: {field: "created_at", order: "DESC"},
    })

    const {
        data: statusData,
        loading: loadingStatus,
        error: statusError,
        refetch,
    } = useQuery<IGetVoteNotificationStatusResult>(GET_VOTE_NOTIFICATION_STATUS, {
        variables: {electionEventId},
        skip: !electionEventId,
        fetchPolicy: "network-only",
        notifyOnNetworkStatusChange: true,
        context: VOTE_NOTIFICATION_REQUEST_CONTEXT,
    })
    const status = electionEventId ? statusData?.vote_notification_status : undefined

    const refresh = async () => {
        try {
            await refetch()
        } catch (error) {
            notify(
                t("integrationsScreen.voteNotifications.status.loadError", {
                    error: errorMessage(error),
                }),
                {type: "error"}
            )
        }
    }

    const downloadReconciliation = async () => {
        if (!electionEventId) {
            return
        }
        setDownloading(true)
        try {
            const {data} = await client.query<IGetVoteNotificationReconciliationResult>({
                query: GET_VOTE_NOTIFICATION_RECONCILIATION,
                variables: {electionEventId},
                fetchPolicy: "no-cache",
                context: VOTE_NOTIFICATION_REQUEST_CONTEXT,
            })
            const document = data?.vote_notification_reconciliation?.document
            if (!document) {
                throw new Error(t("integrationsScreen.voteNotifications.noAnswer"))
            }
            downloadTextFile(reconciliationFileName(electionEventId), document, JWS_MIME_TYPE)
        } catch (error) {
            notify(
                t("integrationsScreen.voteNotifications.reconciliation.error", {
                    error: errorMessage(error),
                }),
                {type: "error"}
            )
        } finally {
            setDownloading(false)
        }
    }

    return (
        <VoteNotificationSection
            title={t("integrationsScreen.voteNotifications.status.title")}
            description={t("integrationsScreen.voteNotifications.reconciliation.helperText")}
        >
            <Box sx={{display: "flex", gap: 1, flexWrap: "wrap", alignItems: "center"}}>
                <TextField
                    select
                    size="small"
                    label={t("integrationsScreen.voteNotifications.status.electionEvent")}
                    value={electionEventId}
                    onChange={(event) => setElectionEventId(event.target.value)}
                    disabled={loadingEvents}
                    sx={{flex: "1 1 320px", maxWidth: 480}}
                >
                    {(electionEvents ?? []).map((electionEvent) => (
                        <MenuItem key={electionEvent.id} value={electionEvent.id}>
                            {aliasRenderer(electionEvent)}
                        </MenuItem>
                    ))}
                </TextField>
                <Button
                    variant="outlined"
                    startIcon={loadingStatus ? <CircularProgress size={16} /> : <RefreshIcon />}
                    onClick={refresh}
                    disabled={!electionEventId || loadingStatus}
                >
                    {t("integrationsScreen.voteNotifications.status.refresh")}
                </Button>
                <Button
                    variant="outlined"
                    startIcon={<ReplayIcon />}
                    onClick={() => setResending(true)}
                    disabled={loadingStatus || !status || !hasUnsentNotifications(status)}
                >
                    {t("integrationsScreen.voteNotifications.resend.button")}
                </Button>
                <Button
                    variant="outlined"
                    startIcon={downloading ? <CircularProgress size={16} /> : <DownloadIcon />}
                    onClick={downloadReconciliation}
                    disabled={!electionEventId || downloading}
                >
                    {t("integrationsScreen.voteNotifications.reconciliation.download")}
                </Button>
            </Box>
            {eventsError ? (
                <Alert severity="error">
                    {t("integrationsScreen.voteNotifications.status.eventsLoadError", {
                        error: errorMessage(eventsError),
                    })}
                </Alert>
            ) : null}
            {electionEventId && statusError ? (
                <Alert severity="error">
                    {t("integrationsScreen.voteNotifications.status.loadError", {
                        error: statusError.message,
                    })}
                </Alert>
            ) : null}
            {status ? (
                <Box
                    sx={{
                        display: "grid",
                        gridTemplateColumns: "repeat(auto-fit, minmax(150px, 1fr))",
                        gap: 1.5,
                    }}
                >
                    {STATUS_COUNTS.map(({field, label, color}) => (
                        <Paper key={field} variant="outlined" sx={{p: 1.5, borderRadius: 2}}>
                            <Typography variant="caption" color="text.secondary">
                                {t(`integrationsScreen.voteNotifications.status.${label}`)}
                            </Typography>
                            <Typography
                                variant="h5"
                                component="p"
                                sx={{m: 0, color: status[field] > 0 ? color : "text.disabled"}}
                            >
                                {status[field]}
                            </Typography>
                        </Paper>
                    ))}
                    <Paper variant="outlined" sx={{p: 1.5, borderRadius: 2}}>
                        <Typography variant="caption" color="text.secondary">
                            {t("integrationsScreen.voteNotifications.status.oldestPending")}
                        </Typography>
                        <Typography variant="body1" sx={{m: 0, mt: 0.5}}>
                            {status.oldest_pending
                                ? new Date(status.oldest_pending).toLocaleString()
                                : t("integrationsScreen.voteNotifications.status.none")}
                        </Typography>
                    </Paper>
                </Box>
            ) : null}
            {resending && status ? (
                <ResendVoteNotificationsDialog
                    electionEventId={electionEventId}
                    status={status}
                    onClose={() => setResending(false)}
                    onResent={refresh}
                />
            ) : null}
        </VoteNotificationSection>
    )
}
