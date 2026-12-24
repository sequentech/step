// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useState} from "react"
import {
    Button,
    Dialog,
    DialogActions,
    DialogContent,
    DialogContentText,
    DialogTitle,
} from "@mui/material"
import {Lock, LockOpen} from "@mui/icons-material"
import {useNotify, useRefresh} from "react-admin"
import {useMutation} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {MANAGE_ELECTION_DATES} from "@/queries/ManageElectionDates"
import {getGraphQLActionErrorReason} from "@/services/graphqlActionError"
import type {
    ManageElectionDatesMutation,
    ManageElectionDatesMutationVariables,
    Sequent_Backend_Election_Event,
} from "@/gql/graphql"
import {ToolbarIconButton} from "@/components/ToolbarIconButtons"
import {AuthContext} from "@/providers/AuthContextProvider"
import {IPermissions} from "@/types/keycloak"
import {EventProcessors} from "../ScheduledEvents/CreateScheduledEvent"

const prefix = "electionEventScreen.field.lockdownState.now"

/**
 * "Lock down now" / "End lockdown now" for a demo or an operator who doesn't
 * know the time in advance (meta#15671). Each schedules the event-wide
 * lockdown transition at the current instant; the scheduler applies it within
 * seconds through the usual trusted path and `LockdownChanged` log entry.
 */
export const LockdownNowButton: React.FC<{
    event: Sequent_Backend_Election_Event
    locked: boolean
    /** An icon of the Publish toolbar, instead of a button with its text */
    iconOnly?: boolean
}> = ({event, locked, iconOnly = false}) => {
    const {t} = useTranslation()
    const auth = useContext(AuthContext)
    const notify = useNotify()
    const refresh = useRefresh()
    const [confirming, setConfirming] = useState(false)
    const [manageDates, {loading}] = useMutation<
        ManageElectionDatesMutation,
        ManageElectionDatesMutationVariables
    >(MANAGE_ELECTION_DATES, {
        context: {headers: {"x-hasura-role": IPermissions.SCHEDULED_EVENT_WRITE}},
    })
    if (
        event.is_archived ||
        !auth.isAuthorized(true, event.tenant_id, IPermissions.SCHEDULED_EVENT_WRITE)
    ) {
        return null
    }
    const action = locked ? "end" : "start"
    const label = String(t(`${prefix}.${action}`))

    const confirm = async () => {
        setConfirming(false)
        try {
            const {data} = await manageDates({
                variables: {
                    electionEventId: event.id,
                    electionId: null,
                    eventProcessor: locked
                        ? EventProcessors.END_LOCKDOWN_PERIOD
                        : EventProcessors.START_LOCKDOWN_PERIOD,
                    scheduledDate: new Date().toISOString(),
                },
            })
            const error = data?.manage_election_dates?.error_msg
            if (error) {
                notify(error, {type: "error"})
            } else {
                notify(t(`${prefix}.${action}Scheduled`), {type: "info"})
            }
            refresh()
        } catch (error) {
            notify(getGraphQLActionErrorReason(error) ?? t("eventsScreen.messages.editError"), {
                type: "error",
            })
        }
    }

    return (
        <>
            {iconOnly ? (
                <ToolbarIconButton
                    className="lockdown-now-button"
                    label={label}
                    icon={locked ? <LockOpen /> : <Lock />}
                    disabled={loading}
                    onClick={() => setConfirming(true)}
                />
            ) : (
                <Button
                    className="lockdown-now-button"
                    size="small"
                    variant="outlined"
                    color={locked ? "primary" : "warning"}
                    disabled={loading}
                    onClick={() => setConfirming(true)}
                >
                    {label}
                </Button>
            )}
            <Dialog open={confirming} onClose={() => setConfirming(false)}>
                <DialogTitle>{label}</DialogTitle>
                <DialogContent>
                    <DialogContentText>{t(`${prefix}.${action}Confirm`)}</DialogContentText>
                </DialogContent>
                <DialogActions>
                    <Button onClick={() => setConfirming(false)}>{t("common.label.cancel")}</Button>
                    <Button onClick={confirm} variant="contained">
                        {t(`${prefix}.${action}Ok`)}
                    </Button>
                </DialogActions>
            </Dialog>
        </>
    )
}
