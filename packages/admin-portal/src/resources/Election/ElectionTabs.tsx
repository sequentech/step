// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {Suspense, useContext, useMemo, useState} from "react"
import {useTranslation} from "react-i18next"
import {EventTimeZoneProvider} from "@/providers/EventTimeZoneProvider"
import {
    useGetOne,
    useRecordContext,
    useSidebarState,
    Identifier,
    RecordContextProvider,
} from "react-admin"
import {v4 as uuidv4} from "uuid"

import {AuthContext} from "@/providers/AuthContextProvider"
import ElectionHeader from "@/components/ElectionHeader"
import {ListIpAddress} from "@/resources/ElectionEvent/ListIpAddress"
import DashboardElection from "@/components/dashboard/election/Dashboard"
import {BallotBoxesCard} from "@/components/dashboard/election/BallotBoxesCard"
import {BallotBoxesSection} from "@/components/dashboard/election/BallotBoxesSection"
import {MonitoringDashboardTab} from "@/components/monitoring/MonitoringDashboardTab"
import {monitoringLock} from "@/components/monitoring/useMonitoringPermissions"
import {Sequent_Backend_Election, Sequent_Backend_Election_Event} from "@/gql/graphql"
import {Publish} from "../Publish/Publish"
import {EditElectionData} from "./ElectionData"
import {EPublishType} from "../Publish/EPublishType"
import {IPermissions} from "@/types/keycloak"
import {EditElectionEventUsers} from "../ElectionEvent/EditElectionEventUsers"
import {ResourceListStyles} from "@/components/styles/ResourceListStyles"
import {Box, Typography} from "@mui/material"
import {EElectionEventLockedDown, i18n, translateFromPresentation} from "@sequentech/ui-core"
import {EditElectionEventApprovals} from "../ElectionEvent/EditElectionEventApprovals"
import {Tabs} from "@/components/Tabs"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {TallySheetWizard, WizardSteps} from "../TallySheet/TallySheetWizard"
import {Sequent_Backend_Contest} from "../../gql/graphql"
import {ListTallySheet} from "../TallySheet/ListTallySheet"

// ---------------------------------------------------------------------
// Stable Tab Components
// ---------------------------------------------------------------------

const DashboardTab: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election>()
    // The lockdown is a property of the election event, not of the election.
    const {data: electionEvent} = useGetOne<Sequent_Backend_Election_Event>(
        "sequent_backend_election_event",
        {id: record?.election_event_id},
        {enabled: Boolean(record?.election_event_id)}
    )
    // Unknown until the event has loaded, so configure actions do not flash.
    const lock = monitoringLock(electionEvent)
    // Always shown under the standard dashboard; under the monitoring
    // dashboards, the viewer may hide it.
    const ballotBoxes = {
        electionEventId: record?.election_event_id,
        electionId: record?.id,
        election: record,
    }
    return (
        <Suspense fallback={<div>Loading Dashboard...</div>}>
            <Box sx={{width: "100%", minWidth: 0}}>
                <MonitoringDashboardTab
                    electionEventId={record?.election_event_id}
                    electionId={record?.id}
                    lock={lock}
                    legacy={
                        <>
                            <DashboardElection />
                            <BallotBoxesCard {...ballotBoxes} />
                        </>
                    }
                    below={<BallotBoxesSection {...ballotBoxes} />}
                    footer={<ListIpAddress />}
                />
            </Box>
        </Suspense>
    )
}

const DataTab: React.FC = () => (
    <Suspense fallback={<div>Loading Data...</div>}>
        <EditElectionData />
    </Suspense>
)

const VotersTab: React.FC = () => {
    return (
        <Suspense fallback={<div>Loading Voters...</div>}>
            <EditElectionEventUsers />
        </Suspense>
    )
}

const PublishTab: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election>()
    const [key] = useState(() => uuidv4()) // Stable key per mount
    return (
        <Suspense fallback={<div>Loading Publish...</div>}>
            <Publish
                key={key}
                electionEventId={record?.election_event_id}
                electionId={record?.id}
                type={EPublishType.Election}
            />
        </Suspense>
    )
}

const ApprovalsTab: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election>()
    return (
        <Suspense fallback={<div>Loading Approvals...</div>}>
            <EditElectionEventApprovals
                electionEventId={record?.election_event_id}
                electionId={record?.id}
            />
        </Suspense>
    )
}

const TallySheetsTab: React.FC = () => {
    const [action, setAction] = useState<number>(WizardSteps.List)
    const [refresh, setRefresh] = useState<string | null>(null)
    const [tallySheetId, setTallySheetId] = useState<Identifier | undefined>()
    const electionRecord = useRecordContext<Sequent_Backend_Election>()

    const handleAction = (action: number, id?: Identifier) => {
        setAction(action)
        setRefresh(new Date().getTime().toString())
        if (id) {
            setTallySheetId(id)
        }
    }

    if (!electionRecord) {
        return null
    }

    return (
        <Suspense fallback={<div>Loading Tally Sheets...</div>}>
            <ElectionHeader title="tallysheet.title" subtitle="tallysheet.subtitle" />
            {action === WizardSteps.List ? (
                <ListTallySheet
                    election={electionRecord}
                    doAction={handleAction}
                    reload={refresh}
                />
            ) : action === WizardSteps.Start ? (
                <TallySheetWizard
                    election={electionRecord}
                    action={action}
                    doAction={handleAction}
                />
            ) : action === WizardSteps.Edit ? (
                <TallySheetWizard
                    tallySheetId={tallySheetId}
                    election={electionRecord}
                    action={action}
                    doAction={handleAction}
                />
            ) : action === WizardSteps.Confirm ? (
                <TallySheetWizard
                    tallySheetId={tallySheetId}
                    election={electionRecord}
                    action={action}
                    doAction={handleAction}
                />
            ) : action === WizardSteps.View ? (
                <TallySheetWizard
                    tallySheetId={tallySheetId}
                    election={electionRecord}
                    action={action}
                    doAction={handleAction}
                />
            ) : null}
        </Suspense>
    )
}

// ---------------------------------------------------------------------
// Main Component
// ---------------------------------------------------------------------
export const ElectionTabs: React.FC = () => {
    const electionRecord = useRecordContext<Sequent_Backend_Election>()
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const usersPermissionLabels = authContext.permissionLabels
    const [open] = useSidebarState()
    const aliasRenderer = useAliasRenderer()

    // The lockdown is a property of the election event, not of the election.
    const {data: electionEvent} = useGetOne<Sequent_Backend_Election_Event>(
        "sequent_backend_election_event",
        {id: electionRecord?.election_event_id},
        {enabled: Boolean(electionRecord?.election_event_id)}
    )
    const isElectionEventLocked =
        electionEvent?.presentation?.locked_down === EElectionEventLockedDown.LOCKED_DOWN

    // Permission checks
    const showDashboard = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_DASHBOARD_TAB
    )

    const showData = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_DATA_TAB
    )

    const showVoters = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_VOTERS_TAB
    )

    const showPublish = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_PUBLISH_TAB
    )

    // Approvals go on until voting stops, lockdown or not (meta#15671).
    const showApprovalsExecution = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_APPROVALS_TAB
    )

    const showTallySheets = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.TALLY_SHEET_VIEW
    )

    // Checked while rendering, so no tab mounts for an election the user may not see.
    const hasPermissionToViewElection = !(
        usersPermissionLabels &&
        electionRecord?.permission_label &&
        !usersPermissionLabels.includes(electionRecord.permission_label)
    )

    // Build tabs with stable references
    const tabs = useMemo(() => {
        const result: Array<{
            id?: string
            label: string
            component: React.FC
            action?: (index: number) => void
        }> = []

        if (showDashboard) {
            result.push({
                label: t("electionScreen.tabs.dashboard"),
                component: DashboardTab,
            })
        }

        if (showData) {
            result.push({
                label: t("electionScreen.tabs.data"),
                component: DataTab,
            })
        }

        if (showVoters) {
            result.push({
                label: t("electionScreen.tabs.voters"),
                component: VotersTab,
            })
        }

        if (showPublish) {
            result.push({
                id: "publish",
                label: t("electionScreen.tabs.publish"),
                component: PublishTab,
            })
        }

        if (showApprovalsExecution) {
            result.push({
                label: t("electionScreen.tabs.approvals"),
                component: ApprovalsTab,
            })
        }

        if (showTallySheets) {
            result.push({
                label: t("electionScreen.tabs.tallySheets"),
                component: TallySheetsTab,
            })
        }

        return result
    }, [
        showDashboard,
        showData,
        showVoters,
        showPublish,
        showApprovalsExecution,
        showTallySheets,
        t,
    ])

    if (!electionRecord || !hasPermissionToViewElection) {
        return (
            <ResourceListStyles.EmptyBox>
                <Typography variant="h4" paragraph>
                    {t("electionScreen.common.noPermission")}
                </Typography>
            </ResourceListStyles.EmptyBox>
        )
    }

    return (
        <Box
            sx={{
                maxWidth: `calc(100vw - ${open ? "352px" : "96px"})`,
                bgcolor: "background.paper",
            }}
            className="election-box"
        >
            <ElectionHeader
                title={aliasRenderer(electionRecord)}
                subtitle="electionScreen.common.subtitle"
            />
            <Box sx={{bgcolor: "background.paper"}}>
                <RecordContextProvider value={electionRecord}>
                    {/* The election's screens show their times in its zone. */}
                    <EventTimeZoneProvider event={electionEvent} election={electionRecord}>
                        <Tabs elements={tabs} />
                    </EventTimeZoneProvider>
                </RecordContextProvider>
            </Box>
        </Box>
    )
}
