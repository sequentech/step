// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext} from "react"
import {Alert, Button} from "@mui/material"
import {useGetList} from "react-admin"
import {useTranslation} from "react-i18next"
import {Sequent_Backend_Tally_Session} from "@/gql/graphql"
import {ITallyExecutionStatus} from "@/types/ceremonies"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useEventZonedFormat} from "@/hooks/useZonedFormat"

export const IN_PROGRESS_TALLY_STATUSES: ITallyExecutionStatus[] = [
    ITallyExecutionStatus.NOT_STARTED,
    ITallyExecutionStatus.STARTED,
    ITallyExecutionStatus.CONNECTED,
    ITallyExecutionStatus.IN_PROGRESS,
    ITallyExecutionStatus.AWAITING_INPUT,
]

interface InProgressTallyAlertProps {
    tenantId: string | null | undefined
    electionEventId: string | undefined
    onOpen: (tallySessionId: string) => void
}

/**
 * Warns on the create tally page that a tally session of this election event is
 * still running, and links to it, so nobody creates a second one by mistake.
 */
export const InProgressTallyAlert: React.FC<InProgressTallyAlertProps> = ({
    tenantId,
    electionEventId,
    onOpen,
}) => {
    const {t} = useTranslation()
    const {globalSettings} = useContext(SettingsContext)
    const zonedFormat = useEventZonedFormat(electionEventId)

    const {data} = useGetList<Sequent_Backend_Tally_Session>(
        "sequent_backend_tally_session",
        {
            pagination: {page: 1, perPage: 1},
            sort: {field: "created_at", order: "DESC"},
            filter: {
                tenant_id: tenantId,
                election_event_id: electionEventId,
                execution_status: {
                    format: "hasura-raw-query",
                    value: {_in: IN_PROGRESS_TALLY_STATUSES},
                },
            },
        },
        {
            enabled: !!tenantId && !!electionEventId,
            refetchInterval: globalSettings.QUERY_POLL_INTERVAL_MS,
        }
    )

    const session = data?.[0]
    if (!session) {
        return null
    }

    return (
        <Alert
            severity="warning"
            data-testid="in-progress-tally-alert"
            action={
                <Button color="inherit" size="small" onClick={() => onOpen(session.id)}>
                    {t("tally.inProgress.open")}
                </Button>
            }
        >
            {t("tally.inProgress.warning", {
                date: zonedFormat.format(session.created_at),
            })}
        </Alert>
    )
}
