// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {directHsmApprovalBuild} from "@/lib/signing/operationalApprovalPolicy"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {localOfficerSettings} from "@/lib/signing/localInitializeOfficerApi"
import React, {
    useContext,
    useEffect,
    useMemo,
    useRef,
    useState,
    Suspense,
    lazy,
    useCallback,
} from "react"
import {useRecordContext, useSidebarState, RecordContextProvider} from "react-admin"
import {useQuery} from "@apollo/client"
import {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {GET_ELECTION_EVENT_DASHBOARD_SCOPE} from "@/queries/GetElectionEventDashboardScope"
import ElectionHeader from "@/components/ElectionHeader"
import {AuthContext} from "@/providers/AuthContextProvider"
import {IPermissions} from "@/types/keycloak"
import {useTranslation} from "react-i18next"
import {EventTimeZoneProvider} from "@/providers/EventTimeZoneProvider"
import {FailedSealsBanner} from "@/components/dashboard/FailedSealsBanner"
import {useElectionEventTallyStore} from "@/providers/ElectionEventTallyProvider"
import {v4 as uuidv4} from "uuid"
import {EPublishType} from "../Publish/EPublishType"
import {
    EElectionEventLockedDown,
    EVoterCertificatePolicy,
    IVotingChannelsConfig,
} from "@sequentech/ui-core"
import {Alert, Box, CircularProgress} from "@mui/material"
import {Tabs} from "@/components/Tabs"
import {useNavigate, useLocation} from "react-router-dom"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {LOGS_TAB_ID} from "@/components/logs/messagingLogFilters"
import {VOTERS_TAB_ID, VOTER_LINK_PARAM, voterInLink} from "../User/voterLink"
import {KEYS_TAB_ID, TALLY_TAB_ID} from "@/services/trusteeKeysStepUp"
import {showMessagingTab} from "./messagingTabAccess"
import {
    EEventDashboardScope,
    IEventDashboardScopeQuery,
    needsEventDashboardScope,
    showEventDashboardTab,
} from "./dashboardTabAccess"
import {LockdownBanner} from "./LockdownBanner"
import {LockdownNowButton} from "./LockdownNowButton"
import {ElectionEventDataTab} from "./ElectionEventDataTab"
import {ElectionEventDashboardTab as DashboardTab} from "./ElectionEventDashboardTab"
import {EEventDataMode, useElectionEventDataMode} from "./useElectionEventDataMode"

// ---------------------------------------------------------------------
// Lazy load all tab contents
// ---------------------------------------------------------------------
const EditElectionEventTextData = lazy(() =>
    import("./EditElectionEventTextData").then((m) => ({default: m.default}))
)
const EditElectionEventUsers = lazy(() =>
    import("./EditElectionEventUsers").then((m) => ({default: m.EditElectionEventUsers}))
)
const EditElectionEventMessaging = lazy(() =>
    import("./EditElectionEventMessaging").then((m) => ({default: m.EditElectionEventMessaging}))
)
const EditElectionEventAreas = lazy(() =>
    import("./EditElectionEventAreas").then((m) => ({default: m.EditElectionEventAreas}))
)
const EditElectionEventKeys = lazy(() =>
    import("./EditElectionEventKeys").then((m) => ({default: m.EditElectionEventKeys}))
)
const EditElectionEventSignatures = lazy(() =>
    import("./Signatures/EditElectionEventSignatures").then((m) => ({
        default: m.EditElectionEventSignatures,
    }))
)
const EditElectionEventCAs = lazy(() =>
    import("./EditElectionEventCAs").then((m) => ({default: m.EditElectionEventCAs}))
)
const EditElectionEventIvr = lazy(() =>
    import("./EditElectionEventIvr").then((m) => ({default: m.EditElectionEventIvr}))
)
const EditElectionEventTally = lazy(() =>
    import("./EditElectionEventTally").then((m) => ({default: m.EditElectionEventTally}))
)
const TallySheetImports = lazy(() =>
    import("../TallySheetImport/TallySheetImports").then((m) => ({
        default: m.TallySheetImports,
    }))
)
const Publish = lazy(() =>
    import("@/resources/Publish/Publish").then((m) => ({default: m.Publish}))
)
const ElectoralLog = lazy(() => import("./ElectoralLog").then((m) => ({default: m.ElectoralLog})))
const EditElectionEventTasks = lazy(() =>
    import("./EditElectionEventTasks").then((m) => ({default: m.EditElectionEventTasks}))
)
const EditElectionEventEvents = lazy(() =>
    import("./EditElectionEventScheduledEvents").then((m) => ({
        default: m.EditElectionEventEvents,
    }))
)
const EditElectionEventApprovals = lazy(() =>
    import("./EditElectionEventApprovals").then((m) => ({
        default: m.EditElectionEventApprovals,
    }))
)
const EditElectionEventReports = lazy(() =>
    import("../Reports/EditReportsTab").then((m) => ({default: m.EditReportsTab}))
)

// ---------------------------------------------------------------------
// Stable Tab Components (all use useRecordContext)
// ---------------------------------------------------------------------

const LocalizationTab: React.FC = () => (
    <Suspense fallback={<div>Loading Localization...</div>}>
        <EditElectionEventTextData />
    </Suspense>
)

const VotersTab: React.FC<{
    linkedVoter?: string | null
    onLinkedVoterHandled?: () => void
}> = ({linkedVoter, onLinkedVoterHandled}) => (
    <Suspense fallback={<div>Loading Voters...</div>}>
        <EditElectionEventUsers
            linkedVoter={linkedVoter}
            onLinkedVoterHandled={onLinkedVoterHandled}
        />
    </Suspense>
)

const MessagingTab: React.FC = () => {
    const {t} = useTranslation()
    return (
        <Suspense fallback={<div>{t("common.label.loadingData")}</div>}>
            <EditElectionEventMessaging />
        </Suspense>
    )
}

const AreasTab: React.FC = () => (
    <Suspense fallback={<div>Loading Areas...</div>}>
        <EditElectionEventAreas />
    </Suspense>
)

const KeysTab: React.FC<{showKeysList: string | null}> = ({showKeysList}) => (
    <Suspense fallback={<div>Loading Keys...</div>}>
        <EditElectionEventKeys isShowCeremony={showKeysList} isShowTrusteeCeremony={showKeysList} />
    </Suspense>
)

const SignaturesTab: React.FC = () => {
    const {t} = useTranslation()
    return (
        <Suspense fallback={<div>{t("common.label.loadingData")}</div>}>
            <EditElectionEventSignatures />
        </Suspense>
    )
}

const CAsTab: React.FC = () => {
    const {t} = useTranslation()
    return (
        <Suspense fallback={<div>{t("common.label.loadingData")}</div>}>
            <EditElectionEventCAs />
        </Suspense>
    )
}

const IvrTab: React.FC = () => {
    const {t} = useTranslation()
    return (
        <Suspense fallback={<div>{t("common.label.loadingData")}</div>}>
            <EditElectionEventIvr />
        </Suspense>
    )
}

const TallyTab: React.FC = () => (
    <Suspense fallback={<div>Loading Tally...</div>}>
        <EditElectionEventTally />
    </Suspense>
)

const TallySheetImportsTab: React.FC<{
    openImportId?: string | null
    onOpenImportHandled?: () => void
}> = ({openImportId, onOpenImportHandled}) => (
    <Suspense fallback={<div>Loading Tally Sheet Imports...</div>}>
        <TallySheetImports openImportId={openImportId} onOpenImportHandled={onOpenImportHandled} />
    </Suspense>
)

const PublishTab: React.FC<{showList: string | undefined}> = ({showList}) => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    // The tab is hidden while locked down; the banner then offers ending it (meta#15804).
    const eventActions = useMemo(
        () =>
            record &&
            record.presentation?.locked_down !== EElectionEventLockedDown.LOCKED_DOWN ? (
                <LockdownNowButton event={record} locked={false} />
            ) : null,
        [record]
    )
    return (
        <Suspense fallback={<div>Loading Publish...</div>}>
            <FailedSealsBanner electionEventId={record?.id} presentation={record?.presentation} />
            <Publish
                electionEventId={record?.id}
                type={EPublishType.Event}
                showList={showList}
                eventActions={eventActions}
            />
        </Suspense>
    )
}

const TasksTab: React.FC<{showList: string | undefined}> = ({showList}) => (
    <Suspense fallback={<div>Loading Tasks...</div>}>
        <EditElectionEventTasks showList={showList} />
    </Suspense>
)

const LogsTab: React.FC = () => (
    <Suspense fallback={<div>Loading Logs...</div>}>
        <ElectoralLog />
    </Suspense>
)

const EventsTab: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    return (
        <Suspense fallback={<div>Loading Events...</div>}>
            <EditElectionEventEvents electionEventId={record?.id} />
        </Suspense>
    )
}

const ReportsTab: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    return (
        <Suspense fallback={<div>Loading Reports...</div>}>
            <EditElectionEventReports electionEventId={record?.id} />
        </Suspense>
    )
}

const ApprovalsTab: React.FC<{showList: string | undefined}> = ({showList}) => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    return (
        <Suspense fallback={<div>Loading Approvals...</div>}>
            <EditElectionEventApprovals electionEventId={record?.id} showList={showList} />
        </Suspense>
    )
}

// ---------------------------------------------------------------------
// Main Component
// ---------------------------------------------------------------------
const ElectionEventTabsContent: React.FC<{dashboardScope?: EEventDashboardScope}> = ({
    dashboardScope,
}) => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    const authContext = useContext(AuthContext)
    const {globalSettings: localSettings} = useContext(SettingsContext)
    const dataMode = useElectionEventDataMode(record)
    const {t} = useTranslation()
    const location = useLocation()
    const navigate = useNavigate()
    const refreshRef = useRef<HTMLButtonElement | null>(null)
    const {setTallyId} = useElectionEventTallyStore()
    const [open] = useSidebarState()
    const aliasRenderer = useAliasRenderer()

    // State for tab-specific triggers
    const [showKeysList, setShowKeysList] = useState<string | null>(null)
    const [showTaskList, setShowTaskList] = useState<string | undefined>()
    const [showPublishList, setShowPublishList] = useState<string | undefined>()
    const [showApprovalList, setShowApprovalList] = useState<string | undefined>()
    const [pendingTallySheetImportId, setPendingTallySheetImportId] = useState<string | null>(
        () => {
            const baseUrl = new URL(window.location.href)
            return baseUrl.searchParams.get("tallySheetImportId")
        }
    )
    // A link to a voter (an approved enrollment's) names them; kept past the URL cleanup below.
    const [pendingLinkedVoter, setPendingLinkedVoter] = useState<string | null>(() =>
        voterInLink(window.location.search)
    )
    const [selectedTab, setSelectedTab] = useState(() => {
        const baseUrl = new URL(window.location.href)
        return Number.parseInt(baseUrl.searchParams.get("tabIndex") ?? "0")
    })
    const clearPendingTallySheetImportId = useCallback(() => {
        setPendingTallySheetImportId(null)
        const searchParams = new URLSearchParams(location.search)
        if (searchParams.has("tallySheetImportId")) {
            searchParams.delete("tallySheetImportId")
            const search = searchParams.toString()
            navigate(
                {pathname: location.pathname, search: search ? `?${search}` : ""},
                {replace: true}
            )
        }
    }, [location.pathname, location.search, navigate])

    const clearPendingLinkedVoter = useCallback(() => {
        setPendingLinkedVoter(null)
        const searchParams = new URLSearchParams(location.search)
        if (searchParams.has(VOTER_LINK_PARAM)) {
            searchParams.delete(VOTER_LINK_PARAM)
            const search = searchParams.toString()
            navigate(
                {pathname: location.pathname, search: search ? `?${search}` : ""},
                {replace: true}
            )
        }
    }, [location.pathname, location.search, navigate])

    // Dashboard refresh logic// Dashboard refresh logic
    const [loadedChildren, setLoadedChildren] = useState(0)

    // MEMOIZE THIS!
    const handleChildMount = useCallback(() => {
        setLoadedChildren((prev) => (prev < 2 ? prev + 1 : prev))
    }, [])
    useEffect(() => {
        if (loadedChildren === 1 || loadedChildren === 2) {
            refreshRef.current?.click()
        }
    }, [loadedChildren])

    // Clean URL on mount
    const recordId = record?.id
    useEffect(() => {
        if (recordId) {
            const basePath = location.pathname.split("/").slice(0, 3).join("/")
            navigate(basePath)
        }
    }, [location.pathname, navigate, recordId])

    // Permission checks. Lockdown freezes the event's setup only (meta#15671):
    // approvals, voters, keys, tally, tasks and the schedule stay available.
    const isElectionEventLocked =
        record?.presentation?.locked_down === EElectionEventLockedDown.LOCKED_DOWN

    // Post-limited users see the Dashboard of their own election only.
    const showDashboard = showEventDashboardTab(
        (permissions) => authContext.isAuthorized(true, authContext.tenantId, permissions),
        authContext.permissionLabels,
        dashboardScope
    )
    const showData = dataMode === EEventDataMode.EDIT || dataMode === EEventDataMode.LOCKED_DOWN
    const showTextData =
        !isElectionEventLocked &&
        authContext.isAuthorized(true, authContext.tenantId, IPermissions.ELECTION_EVENT_DATA_TAB)
    const showVoters = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_EVENT_VOTERS_TAB
    )
    // The tab reads with messaging-config-read; with write only, it says so.
    const showMessaging = showMessagingTab(
        (permissions) => authContext.isAuthorized(true, authContext.tenantId, permissions),
        isElectionEventLocked
    )
    const showAreas =
        !isElectionEventLocked &&
        authContext.isAuthorized(true, authContext.tenantId, IPermissions.ELECTION_EVENT_AREAS_TAB)
    const showKeys =
        authContext.isAuthorized(true, authContext.tenantId, [
            IPermissions.ADMIN_CEREMONY,
            IPermissions.TRUSTEE_CEREMONY,
        ]) &&
        authContext.isAuthorized(true, authContext.tenantId, IPermissions.ELECTION_EVENT_KEYS_TAB)
    const showTally =
        authContext.isAuthorized(true, authContext.tenantId, [
            IPermissions.TALLY_READ,
            IPermissions.TALLY_START,
        ]) &&
        authContext.isAuthorized(true, authContext.tenantId, IPermissions.ELECTION_EVENT_TALLY_TAB)
    const showTallySheetImports = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.TALLY_SHEET_IMPORT_VIEW
    )
    const showPublish =
        !isElectionEventLocked &&
        authContext.isAuthorized(
            true,
            authContext.tenantId,
            IPermissions.ELECTION_EVENT_PUBLISH_TAB
        )
    const showLogs = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_EVENT_LOGS_TAB
    )
    const showTasksExecution = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_EVENT_TASKS_TAB
    )
    const showEvents = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_EVENT_SCHEDULED_TAB
    )
    const showReports = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_EVENT_REPORTS_TAB
    )
    const showApprovalsExecution = authContext.isAuthorized(
        true,
        authContext.tenantId,
        IPermissions.ELECTION_EVENT_APPROVALS_TAB
    )
    // The tab and at least one of its sub-tabs; each sub-tab checks its own read permission.
    const showSignatures =
        authContext.isAuthorized(
            true,
            authContext.tenantId,
            IPermissions.ELECTION_EVENT_SIGNATURES_TAB
        ) &&
        authContext.isAuthorized(true, authContext.tenantId, [
            IPermissions.SIGNING_RULES_READ,
            ...(directHsmApprovalBuild() ? [] : [IPermissions.SIGNING_CERTIFICATES_READ]),
            IPermissions.SIGNING_REQUESTS_READ,
        ])
    const showCAs =
        authContext.isAuthorized(true, authContext.tenantId, IPermissions.ELECTION_EVENT_CAS_TAB) &&
        record?.presentation?.voter_certificate_policy === EVoterCertificatePolicy.ENABLED
    const isTelephoneChannelEnabled =
        (record?.voting_channels as IVotingChannelsConfig | undefined)?.telephone ?? false
    const showIvr =
        isTelephoneChannelEnabled &&
        authContext.isAuthorized(true, authContext.tenantId, IPermissions.ELECTION_EVENT_IVR_TAB)

    // -----------------------------------------------------------------
    // Build tabs with 100% stable references
    // -----------------------------------------------------------------
    const tabs = useMemo(() => {
        const result: Array<{
            id?: string
            label: string
            component: React.FC<any>
            props?: any
            action?: (index?: number) => void
        }> = []

        // Dashboard
        if (showDashboard) {
            result.push({
                label: t("electionEventScreen.tabs.dashboard"),
                component: DashboardTab,
                props: {refreshRef, handleChildMount},
            })
        }

        // Data
        if (showData) {
            result.push({
                id: "data",
                label: t("electionEventScreen.tabs.data"),
                component: ElectionEventDataTab,
            })
        }

        // IVR
        if (showIvr) {
            result.push({label: t("electionEventScreen.tabs.ivr"), component: IvrTab})
        }

        // Localization
        if (showTextData) {
            result.push({
                label: t("electionEventScreen.tabs.localization"),
                component: LocalizationTab,
            })
        }

        // Voters
        if (showVoters) {
            result.push({
                id: VOTERS_TAB_ID,
                label: t("electionEventScreen.tabs.voters"),
                component: VotersTab,
                props: {
                    linkedVoter: pendingLinkedVoter,
                    onLinkedVoterHandled: clearPendingLinkedVoter,
                },
            })
        }

        // Messaging
        if (showMessaging) {
            result.push({label: t("messagingEvent.tab"), component: MessagingTab})
        }

        // Areas
        if (showAreas) {
            result.push({label: t("electionEventScreen.tabs.areas"), component: AreasTab})
        }

        // Keys
        if (showKeys) {
            result.push({
                id: KEYS_TAB_ID,
                label: t("electionEventScreen.tabs.keys"),
                component: KeysTab,
                props: {showKeysList},
                action: () => setShowKeysList(uuidv4()),
            })
        }

        // Signatures
        if (showSignatures) {
            result.push({
                id: "signatures",
                label: t("signing.tab.title"),
                component: SignaturesTab,
            })
        }

        // CAs
        if (showCAs) {
            result.push({label: t("electionEventScreen.tabs.cas"), component: CAsTab})
        }

        // Tally
        if (showTally) {
            result.push({
                id: TALLY_TAB_ID,
                label: t("electionEventScreen.tabs.tally"),
                component: TallyTab,
                action: () => setTallyId(null),
            })
        }

        if (showTallySheetImports) {
            result.push({
                id: "tally-sheet-imports",
                label: t("electionEventScreen.tabs.tallySheetImports"),
                component: TallySheetImportsTab,
                props: {
                    openImportId: pendingTallySheetImportId,
                    onOpenImportHandled: clearPendingTallySheetImportId,
                },
            })
        }

        // Publish
        if (showPublish) {
            result.push({
                id: "publish",
                label: t("electionEventScreen.tabs.publish"),
                component: PublishTab,
                props: {showList: showPublishList},
                action: () => setShowPublishList(uuidv4()),
            })
        }

        // Tasks
        if (showTasksExecution) {
            result.push({
                label: t("electionEventScreen.tabs.tasks"),
                component: TasksTab,
                props: {showList: showTaskList},
                action: () => setShowTaskList(uuidv4()),
            })
        }

        // Logs
        if (showLogs) {
            result.push({
                id: LOGS_TAB_ID,
                label: t("electionEventScreen.tabs.logs"),
                component: LogsTab,
            })
        }

        // Events
        if (showEvents) {
            result.push({label: t("electionEventScreen.tabs.events"), component: EventsTab})
        }

        // Reports
        if (showReports) {
            result.push({label: t("electionEventScreen.tabs.reports"), component: ReportsTab})
        }

        // Approvals
        if (showApprovalsExecution) {
            result.push({
                label: t("electionEventScreen.tabs.approvals"),
                component: ApprovalsTab,
                props: {showList: showApprovalList},
                action: () => setShowApprovalList(uuidv4()),
            })
        }

        return result
    }, [
        showDashboard,
        showData,
        showTextData,
        showVoters,
        showMessaging,
        showAreas,
        showKeys,
        showTally,
        showTallySheetImports,
        showPublish,
        showLogs,
        showTasksExecution,
        showEvents,
        showReports,
        showApprovalsExecution,
        showSignatures,
        showCAs,
        showIvr,
        t,
        showKeysList,
        showPublishList,
        showTaskList,
        showApprovalList,
        refreshRef,
        handleChildMount,
        setTallyId,
        pendingTallySheetImportId,
        clearPendingTallySheetImportId,
        pendingLinkedVoter,
        clearPendingLinkedVoter,
    ])

    const localOfficerTabIndex = tabs.findIndex((tab) => tab.id === "signatures")
    const localOfficerReturn =
        new URLSearchParams(location.search).get("tabId") === "local-initialize-officer" &&
        authContext.hasRole("signing-certificates-register") &&
        Boolean(localOfficerSettings(window.location.origin, authContext.tenantId, localSettings))
    useEffect(() => {
        if (localOfficerReturn && localOfficerTabIndex >= 0) setSelectedTab(localOfficerTabIndex)
    }, [localOfficerReturn, localOfficerTabIndex])

    const tallySheetImportsTabIndex = tabs.findIndex((tab) => tab.id === "tally-sheet-imports")
    const dataTabIndex = tabs.findIndex((tab) => tab.id === "data")
    useEffect(() => {
        if (new URLSearchParams(location.search).get("tabId") === "data" && dataTabIndex >= 0) {
            setSelectedTab(dataTabIndex)
        }
    }, [location.search, dataTabIndex])
    const logsTabIndex = tabs.findIndex((tab) => tab.id === LOGS_TAB_ID)

    // The Messaging tab's Failed counts open Logs with `tabId=logs` and a filter.
    useEffect(() => {
        const tabId = new URLSearchParams(location.search).get("tabId")
        if (tabId === LOGS_TAB_ID && logsTabIndex >= 0) {
            setSelectedTab(logsTabIndex)
        }
    }, [location.search, logsTabIndex])
    const votersTabIndex = tabs.findIndex((tab) => tab.id === VOTERS_TAB_ID)

    // An approved enrollment links to its voter with `tabId=voters` and the voter.
    useEffect(() => {
        if (votersTabIndex < 0) {
            return
        }
        const voter = voterInLink(location.search)
        if (new URLSearchParams(location.search).get("tabId") === VOTERS_TAB_ID || voter) {
            setSelectedTab(votersTabIndex)
        }
        if (voter) {
            setPendingLinkedVoter(voter)
        }
    }, [location.search, votersTabIndex])
    const publishTabIndex = tabs.findIndex((tab) => tab.id === "publish")

    // Publish's re-authentication returns with `tabId=publish`: tab positions depend on permissions.
    useEffect(() => {
        const tabId = new URLSearchParams(location.search).get("tabId")
        if (tabId === "publish" && publishTabIndex >= 0) {
            setSelectedTab(publishTabIndex)
        }
    }, [location.search, publishTabIndex])

    const keysTabIndex = tabs.findIndex((tab) => tab.id === KEYS_TAB_ID)
    const tallyTabIndex = tabs.findIndex((tab) => tab.id === TALLY_TAB_ID)

    // The trustee keys sign-in returns with `tabId=keys` or `tabId=tally`, where the upload resumes.
    useEffect(() => {
        const tabId = new URLSearchParams(location.search).get("tabId")
        if (tabId === KEYS_TAB_ID && keysTabIndex >= 0) {
            setSelectedTab(keysTabIndex)
        } else if (tabId === TALLY_TAB_ID && tallyTabIndex >= 0) {
            setSelectedTab(tallyTabIndex)
        }
    }, [location.search, keysTabIndex, tallyTabIndex])

    useEffect(() => {
        const searchParams = new URLSearchParams(location.search)
        const tabId = searchParams.get("tabId")
        const importId = searchParams.get("tallySheetImportId")
        if (tallySheetImportsTabIndex < 0) {
            return
        }
        if (tabId === "tally-sheet-imports" || importId) {
            setSelectedTab(tallySheetImportsTabIndex)
        }
        if (importId) {
            setPendingTallySheetImportId(importId)
        }
    }, [location.search, tallySheetImportsTabIndex])

    if (!record) {
        return (
            <Box>
                <CircularProgress />
            </Box>
        )
    }

    return (
        <Box
            sx={{
                maxWidth: `calc(100vw - ${open ? "352px" : "96px"})`,
                bgcolor: "background.paper",
            }}
            className="events-box"
        >
            <ElectionHeader
                title={aliasRenderer(record)}
                subtitle="electionEventScreen.common.subtitle"
            />
            {isElectionEventLocked && <LockdownBanner event={record} />}
            <Box sx={{bgcolor: "background.paper"}}>
                <RecordContextProvider value={record}>
                    {/* The event's screens show their times in its zones. */}
                    <EventTimeZoneProvider event={record}>
                        {tabs.length ? (
                            <Tabs
                                elements={tabs}
                                selectedTab={selectedTab}
                                onSelectedTabChange={setSelectedTab}
                            />
                        ) : (
                            <Alert severity="info" sx={{m: 2}}>
                                {t("electionEventScreen.noAccessibleTabs")}
                            </Alert>
                        )}
                    </EventTimeZoneProvider>
                </RecordContextProvider>
            </Box>
        </Box>
    )
}

/**
 * A user with permission labels sees the event's Dashboard only when harvest
 * says their labels reach every election of the event. The tabs wait for its
 * answer, so they don't shift when the Dashboard joins them.
 */
export const ElectionEventTabs: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    const authContext = useContext(AuthContext)
    const needsScope = needsEventDashboardScope(
        (permissions) => authContext.isAuthorized(true, authContext.tenantId, permissions),
        authContext.permissionLabels
    )
    const {data, loading} = useQuery<IEventDashboardScopeQuery>(
        GET_ELECTION_EVENT_DASHBOARD_SCOPE,
        {
            variables: {electionEventId: record?.id},
            skip: !needsScope || !record?.id,
            fetchPolicy: "network-only",
        }
    )

    if (loading) {
        return (
            <Box>
                <CircularProgress />
            </Box>
        )
    }

    return <ElectionEventTabsContent dashboardScope={data?.dashboardScope?.scope} />
}
