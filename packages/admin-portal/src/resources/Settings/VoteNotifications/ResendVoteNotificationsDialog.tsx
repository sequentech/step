// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import {useMutation} from "@apollo/client"
import {useTranslation} from "react-i18next"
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
    Typography,
} from "@mui/material"
import {UnsentVoteNotification} from "@/gql/graphql"
import {useWidgetStore} from "@/providers/WidgetsContextProvider"
import {RESEND_VOTE_NOTIFICATIONS} from "@/queries/ResendVoteNotifications"
import {ETasksExecution} from "@/types/tasksExecution"
import {VOTE_NOTIFICATION_REQUEST_CONTEXT} from "./browserFiles"
import {IResendVoteNotificationsResult, IVoteNotificationStatus} from "./types"

const UNSENT = [
    UnsentVoteNotification.Failed,
    UnsentVoteNotification.Expired,
    UnsentVoteNotification.Off,
]

/** Whether some vote of the election event can have its notification sent again. */
export const hasUnsentNotifications = (status: IVoteNotificationStatus): boolean =>
    UNSENT.some((unsent) => status[unsent] > 0)

interface ResendVoteNotificationsDialogProps {
    electionEventId: string
    status: IVoteNotificationStatus
    onClose: () => void
    onResent: () => void
}

/** Asks which notifications of an election event to send again, and starts the task that does. */
export const ResendVoteNotificationsDialog: React.FC<ResendVoteNotificationsDialogProps> = ({
    electionEventId,
    status,
    onClose,
    onResent,
}) => {
    const {t} = useTranslation()
    const [addWidget, setWidgetTaskId] = useWidgetStore()
    // Notifications may have been off on purpose: those votes have to be chosen.
    const [chosen, setChosen] = useState(() =>
        UNSENT.filter((unsent) => unsent !== UnsentVoteNotification.Off && status[unsent] > 0)
    )
    const [error, setError] = useState<string | null>(null)
    const [resend, {loading}] = useMutation<IResendVoteNotificationsResult>(
        RESEND_VOTE_NOTIFICATIONS,
        {context: VOTE_NOTIFICATION_REQUEST_CONTEXT}
    )

    const toggle = (unsent: UnsentVoteNotification) =>
        setChosen((current) =>
            current.includes(unsent)
                ? current.filter((other) => other !== unsent)
                : [...current, unsent]
        )

    const handleClose = () => {
        if (!loading) {
            onClose()
        }
    }

    const handleResend = async () => {
        setError(null)
        try {
            const {data} = await resend({variables: {electionEventId, unsent: chosen}})
            const taskId = data?.resend_vote_notifications?.task_execution.id
            if (!taskId) {
                throw new Error(t("integrationsScreen.voteNotifications.noAnswer"))
            }
            const widget = addWidget(ETasksExecution.RESEND_VOTE_NOTIFICATIONS, false)
            setWidgetTaskId(widget.identifier, taskId, onResent)
            onClose()
        } catch (resendError) {
            setError(
                t("integrationsScreen.voteNotifications.resend.error", {
                    error: resendError instanceof Error ? resendError.message : String(resendError),
                })
            )
        }
    }

    return (
        <Dialog open onClose={handleClose} fullWidth maxWidth="sm">
            <DialogTitle>{t("integrationsScreen.voteNotifications.resend.title")}</DialogTitle>
            <DialogContent>
                <Box sx={{display: "flex", flexDirection: "column", gap: 2}}>
                    <Typography variant="body2">
                        {t("integrationsScreen.voteNotifications.resend.help")}
                    </Typography>
                    {UNSENT.map((unsent) => (
                        <FormControlLabel
                            key={unsent}
                            control={
                                <Checkbox
                                    checked={chosen.includes(unsent)}
                                    onChange={() => toggle(unsent)}
                                    disabled={loading || status[unsent] === 0}
                                />
                            }
                            label={
                                <>
                                    <Typography component="span" sx={{display: "block"}}>
                                        {t(`integrationsScreen.voteNotifications.status.${unsent}`)}
                                        : {status[unsent]}
                                    </Typography>
                                    <Typography
                                        component="span"
                                        variant="caption"
                                        color="text.secondary"
                                        sx={{display: "block"}}
                                    >
                                        {t(`integrationsScreen.voteNotifications.resend.${unsent}`)}
                                    </Typography>
                                </>
                            }
                        />
                    ))}
                    {error ? <Alert severity="error">{error}</Alert> : null}
                </Box>
            </DialogContent>
            <DialogActions>
                <Button onClick={handleClose} disabled={loading}>
                    {t("common.label.cancel")}
                </Button>
                <Button
                    variant="contained"
                    onClick={handleResend}
                    disabled={loading || chosen.length === 0}
                >
                    {loading ? (
                        <CircularProgress size={20} />
                    ) : (
                        t("integrationsScreen.voteNotifications.resend.button")
                    )}
                </Button>
            </DialogActions>
        </Dialog>
    )
}
