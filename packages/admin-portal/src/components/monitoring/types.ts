// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Monitoring types, in one place so they can be swapped for the generated
// GraphQL types once the Hasura actions are in the schema. Field names follow
// the Harvest JSON (snake_case); configuration documents mirror
// `sequent_core::monitoring::config`.

/**
 * How often the dashboard asks whether a new snapshot is live, when the
 * server does not report its snapshot interval (`refresh_seconds`).
 */
export const MONITORING_DEFAULT_REFRESH_MS = 30_000

/** The dashboard never asks more often than this, whatever the server reports. */
export const MONITORING_MIN_REFRESH_MS = 5_000

/** Frame height when the widget YAML sets none. */
export const DEFAULT_WIDGET_HEIGHT = 280

/** Chart widths are requested in steps of this many pixels, so renders cache. */
export const WIDTH_BUCKET_PX = 40

/**
 * No chart is drawn narrower than this: narrower, the renderer cuts every
 * label and draws marks of no width. A narrower frame scales the chart down.
 */
export const MIN_RENDER_WIDTH_PX = 360

/** How long a resize settles before a new width is requested. */
export const WIDTH_DEBOUNCE_MS = 200

export const GRID_COLUMNS = 12

/** Result column the renderer orders by; the data table does not show it. */
export const POSITION_COLUMN = "position"

export enum EMonitoringMode {
    LEGACY = "LEGACY",
    CONFIGURED = "CONFIGURED",
}

/** Whether the dashboard is viewed or being edited; editing pauses polling. */
export enum EMonitoringViewMode {
    VIEW = "VIEW",
    EDIT = "EDIT",
}

export enum EMonitoringCapability {
    GRANTED = "GRANTED",
    DENIED = "DENIED",
}

export enum EScopeSelector {
    REGION = "region",
    POST = "post",
    COUNTRY = "country",
}

export const SCOPE_SELECTORS: EScopeSelector[] = [
    EScopeSelector.REGION,
    EScopeSelector.POST,
    EScopeSelector.COUNTRY,
]

export enum ESelectorControl {
    DROPDOWN = "dropdown",
    TOGGLE = "toggle",
}

export enum EDynamicOptions {
    EVENT_DAYS = "event_days",
}

export enum EDataSource {
    VOTER_TURNOUT = "voter_turnout",
    TEST_VOTING = "test_voting",
    ENROLLMENT_DECISIONS = "enrollment_decisions",
    VOTING_CREDENTIALS = "voting_credentials",
    POLL_STATUS = "poll_status",
    FINAL_TESTING_LOCKDOWN = "final_testing_lockdown",
    COUNTING_TRANSMISSION = "counting_transmission",
    VOTING_ENROLLMENT_ACTIVITY = "voting_enrollment_activity",
    ACCESS_SECURITY = "access_security",
    ATTACK_DETECTIONS = "attack_detections",
    HELPDESK = "helpdesk",
}

export enum EProducerState {
    CONNECTED = "CONNECTED",
    NOT_CONNECTED = "NOT_CONNECTED",
}

export enum EWidgetRenderState {
    RENDERED = "RENDERED",
    NOT_CONNECTED = "NOT_CONNECTED",
    NO_SNAPSHOT = "NO_SNAPSHOT",
    SCOPE_PENDING = "SCOPE_PENDING",
    RENDER_FAILED = "RENDER_FAILED",
    INVALID = "INVALID",
}

/** Why a widget is SCOPE_PENDING, when Harvest says. */
export enum EPendingReason {
    /** The settings were saved and the next count, with them, has not finished. */
    SETTINGS_PENDING = "SETTINGS_PENDING",
}

/** Why the portal itself could not show a widget, beside the server's states. */
export enum EWidgetFailure {
    REQUEST_FAILED = "REQUEST_FAILED",
}

export type MonitoringUnavailableState =
    | Exclude<EWidgetRenderState, EWidgetRenderState.RENDERED>
    | EWidgetFailure

/**
 * What the server notes about a widget's figures, as
 * `sequent_core::monitoring::payload::Notice` names it. A code this build does
 * not know is still shown, as words.
 */
export enum EMonitoringNotice {
    UNREGISTERED_ATTEMPTS_AT_EVENT_SCOPE_ONLY = "UNREGISTERED_ATTEMPTS_AT_EVENT_SCOPE_ONLY",
    UNREGISTERED_ATTEMPTS_EXCLUDED = "UNREGISTERED_ATTEMPTS_EXCLUDED",
    VOTING_ACTIVITY_UNAVAILABLE_FOR_COUNTRY = "VOTING_ACTIVITY_UNAVAILABLE_FOR_COUNTRY",
    VOTING_ACTIVITY_UNAVAILABLE_FOR_REGION = "VOTING_ACTIVITY_UNAVAILABLE_FOR_REGION",
    /** Voting credentials: counted when the password is set, until their issue is recorded. */
    CREDENTIALS_ISSUED_WHEN_PASSWORD_SET = "CREDENTIALS_ISSUED_WHEN_PASSWORD_SET",
    /** Attack detections: counted from sign-in events by Step's rules, until a detection feed is connected. */
    DETECTIONS_BY_SIGN_IN_RULES = "DETECTIONS_BY_SIGN_IN_RULES",
    /** Helpdesk: the issues recorded in Step, until a helpdesk system is connected. */
    ISSUES_RECORDED_IN_STEP = "ISSUES_RECORDED_IN_STEP",
    /** Drawn with the live configuration: the snapshot's has not this widget yet. */
    CONFIG_NEWER_THAN_SNAPSHOT = "CONFIG_NEWER_THAN_SNAPSHOT",
    /** Drawn with the live configuration: the snapshot's is no longer kept. */
    CONFIG_AT_SNAPSHOT_UNAVAILABLE = "CONFIG_AT_SNAPSHOT_UNAVAILABLE",
}

export enum EColorScheme {
    LIGHT = "LIGHT",
    DARK = "DARK",
}

export enum EProblemSeverity {
    ERROR = "ERROR",
    WARNING = "WARNING",
}

export enum EMonitoringExportFormat {
    CSV = "CSV",
    SQL = "SQL",
}

export enum EColumnKind {
    TEXT = "text",
    INTEGER = "integer",
    NUMBER = "number",
}

export enum EConfigKind {
    DASHBOARD = "dashboard",
    WIDGET = "widget",
    THEME = "theme",
    SETTINGS = "settings",
}

export enum EConfigChange {
    UPSERT = "UPSERT",
    DELETE = "DELETE",
}

export enum EValidationResult {
    VALID = "VALID",
    INVALID = "INVALID",
}

/** Where a helpdesk issue stands; every issue not resolved is pending. */
export enum EHelpdeskIssueStatus {
    OPEN = "OPEN",
    IN_PROGRESS = "IN_PROGRESS",
    RESOLVED = "RESOLVED",
}

/** Which helpdesk issues the list shows. */
export enum EHelpdeskIssueFilter {
    ALL = "ALL",
    /** Every issue not resolved. */
    PENDING = "PENDING",
    RESOLVED = "RESOLVED",
}

/** A helpdesk issue's category is at most this many characters. */
export const HELPDESK_CATEGORY_MAX_LENGTH = 100

/** Helpdesk issues listed at once. */
export const HELPDESK_PAGE_SIZE = 20

// ---------------------------------------------------------------------
// Configuration documents (sequent_core::monitoring::config)
// ---------------------------------------------------------------------

/** `when: {selector: grain, in: [hour]}` */
export interface MonitoringCondition {
    selector: string
    in: string[]
}

export interface MonitoringSelector {
    label: string
    /** Value to label, in display order. */
    options?: Record<string, string>
    options_from?: EDynamicOptions
    default?: string
    control?: ESelectorControl
    when?: MonitoringCondition
    maps?: Record<string, unknown>
}

export interface MonitoringWidget {
    id: string
    title: string
    /** A line under the title: what the figures are taken of. */
    description?: string
    source: EDataSource | string
    requirements?: string[]
    follows?: EScopeSelector[]
    selectors?: Record<string, MonitoringSelector>
    query?: Record<string, unknown>
    queries?: Record<string, Record<string, unknown>>
    chart: unknown
    height?: number
}

export interface MonitoringLayoutItem {
    widget: string
    width: number
    values?: Record<string, string>
}

export interface MonitoringDashboard {
    id: string
    title: string
    /** A line under the dashboard's heading. */
    description?: string
    /** The heading the switcher lists the dashboard under. */
    section?: string
    requirements?: string[]
    order?: number
    selectors?: EScopeSelector[]
    theme?: string
    layout: MonitoringLayoutItem[]
}

/** `{label: Region, all: All regions}` */
export interface MonitoringSelectorWords {
    label: string
    all: string
}

// ---------------------------------------------------------------------
// Harvest responses
// ---------------------------------------------------------------------

export interface MonitoringSnapshot {
    revision: number
    as_of: string
    checked_at?: string | null
}

export interface MonitoringDashboardSummary {
    id: string
    title: string
    /** The heading the switcher lists it under; absent from older servers. */
    section?: string | null
    requirements: string[]
    widget_count: number
}

/** The preset an event's configuration was last reset to. */
export interface MonitoringPresetName {
    id: string
    title: string
}

export interface MonitoringListDashboardsResponse {
    mode: EMonitoringMode
    /** Absent before a reset, and from older servers. */
    preset?: MonitoringPresetName | null
    dashboards: MonitoringDashboardSummary[]
    snapshot?: MonitoringSnapshot | null
    /** Seconds between two snapshot passes; absent from older servers. */
    refresh_seconds?: number | null
}

export interface MonitoringScopeOption {
    key: string
    label: string
}

export interface MonitoringPostOption extends MonitoringScopeOption {
    region?: string | null
}

export interface MonitoringScopeOptions {
    regions: MonitoringScopeOption[]
    posts: MonitoringPostOption[]
    countries: MonitoringScopeOption[]
}

export interface MonitoringSettingsView {
    unknown_label?: string | null
    selectors?: Partial<Record<EScopeSelector, MonitoringSelectorWords>>
    /** Who delivers the attack detection feed, which the interim figures' notice names. */
    detections_owner?: string | null
}

export interface MonitoringSourceInfo {
    counting_unit: string
    measures: string[]
    templates: string[]
    dimensions: string[]
    producer: EProducerState
    reason?: string | null
}

/** A widget definition as the server sends it; not yet checked. */
export interface MonitoringWidgetEntry {
    definition: unknown
    revision: number
}

export interface MonitoringGetDashboardResponse {
    dashboard: unknown
    dashboard_revision: number
    widgets: Record<string, MonitoringWidgetEntry>
    theme?: {id: string; revision: number} | null
    settings: MonitoringSettingsView
    settings_revision: number
    /** The election event's primary timezone (IANA): figures, days and export ranges are in it. */
    time_zone: string
    scope_options: MonitoringScopeOptions
    restricted: boolean
    pinned_post?: string | null
    sources: Record<string, MonitoringSourceInfo>
    snapshot?: MonitoringSnapshot | null
    /**
     * Days with activity (`YYYY-MM-DD` in the event's primary zone) for the
     * widgets that pick a day: the options of `options_from: event_days`.
     */
    event_days: string[]
    /** Seconds between two snapshot passes; absent from older servers. */
    refresh_seconds?: number | null
}

export interface MonitoringProblem {
    severity: EProblemSeverity
    code: string
    path: string
    message: string
}

export interface MonitoringTableColumn {
    name: string
    kind: EColumnKind | string
}

export interface MonitoringTable {
    columns: MonitoringTableColumn[]
    rows: unknown[][]
}

/** One governed query's rows, named as in the widget's `queries`. */
export interface MonitoringQueryTable {
    query: string
    table?: MonitoringTable | null
}

export interface MonitoringScope {
    region?: string
    post?: string
    country?: string
}

export interface MonitoringRenderWidgetRequest {
    election_event_id: string
    election_id?: string
    dashboard_id: string
    widget_id: string
    scope: MonitoringScope
    selector_values: Record<string, string>
    snapshot_revision?: number
    width: number
    color_scheme: EColorScheme
    locale: string
    draft?: {widget_yaml?: string; theme_yaml?: string}
}

export interface MonitoringRenderWidgetResponse {
    state: EWidgetRenderState
    reason?: string | null
    svg?: string | null
    /** The first query's rows. */
    table?: MonitoringTable | null
    /** Every governed query's rows, in widget order; absent from older backends. */
    tables?: MonitoringQueryTable[] | null
    notices: string[]
    diagnostics: MonitoringProblem[]
    ignored_selectors: string[]
    render_ms?: number | null
    snapshot_revision?: number | null
    as_of?: string | null
}

export interface MonitoringTaskExecution {
    id: string
    name?: string
    execution_status?: string
}

export interface MonitoringExportRequest {
    election_event_id: string
    election_id?: string
    dashboard_id: string
    widget_id?: string
    scope: MonitoringScope
    selector_values: Record<string, string>
    snapshot_revision: number
    format: EMonitoringExportFormat
    from?: string
    to?: string
}

export interface MonitoringExportResponse {
    document_id: string
    task_execution: MonitoringTaskExecution
}

export interface MonitoringValidateConfigResponse {
    result: EValidationResult
    problems: MonitoringProblem[]
    preview?: MonitoringRenderWidgetResponse | null
}

export interface MonitoringSaveConfigResponse {
    revision: number
    generation: number
}

export interface MonitoringConfigAuthor {
    id: string
    name?: string | null
}

export interface MonitoringConfigDocument {
    kind: EConfigKind
    key: string
    revision: number
    origin: string
    author?: MonitoringConfigAuthor | null
    created_at: string
    sha256: string
}

export interface MonitoringGetConfigResponse {
    yaml: string
    revision: number
    origin: string
    author?: MonitoringConfigAuthor | null
    created_at: string
    history: Array<Omit<MonitoringConfigDocument, "kind" | "key" | "sha256">>
}

export interface MonitoringPreset {
    id: string
    version: string
    title: string
}

export interface MonitoringHelpdeskIssue {
    id: string
    post_id?: string | null
    /** The Post's (election's) name. */
    post?: string | null
    region?: string | null
    category: string
    status: EHelpdeskIssueStatus
    /** RFC 3339, UTC. */
    reported_at: string
    resolved_at?: string | null
    /** The issue's reference in a helpdesk system, unique in the event. */
    external_id?: string | null
}

/** An issue as record-issues takes it: one whose `external_id` the event has updates that issue. */
export interface MonitoringHelpdeskIssueInput {
    external_id?: string
    post_id?: string
    region?: string
    category: string
    status?: EHelpdeskIssueStatus
    reported_at?: string
    resolved_at?: string
}

export interface MonitoringListHelpdeskIssuesResponse {
    /** The newest reported first. */
    issues: MonitoringHelpdeskIssue[]
    /** Every issue the filter keeps, beyond this page. */
    total: number
}

// ---------------------------------------------------------------------
// Portal state
// ---------------------------------------------------------------------

export type MonitoringScopeValues = MonitoringScope

export interface MonitoringState {
    dashboardId: string | null
    dashboardValues: MonitoringScopeValues
    /**
     * Viewer's picks by `dashboard/placement` (the layout cell's key), then
     * selector name. Sessions saved by earlier portals key them by
     * `dashboard/widget id`, which still apply to every placement.
     */
    widgetValues: Record<string, Record<string, string>>
    mode: EMonitoringViewMode
}

// ---------------------------------------------------------------------
// GraphQL operation results (Hasura actions over the Harvest routes)
// ---------------------------------------------------------------------

export interface MonitoringListDashboardsQuery {
    monitoringListDashboards: MonitoringListDashboardsResponse
}

export interface MonitoringListDashboardsVariables {
    electionEventId: string
    electionId?: string | null
}

export interface MonitoringGetDashboardQuery {
    monitoringGetDashboard: MonitoringGetDashboardResponse
}

export interface MonitoringGetDashboardVariables extends MonitoringListDashboardsVariables {
    dashboardId: string
}

export interface MonitoringRenderWidgetQuery {
    monitoringRenderWidget: MonitoringRenderWidgetResponse
}

export interface MonitoringRenderWidgetVariables extends MonitoringGetDashboardVariables {
    widgetId: string
    scope: MonitoringScope
    selectorValues: Record<string, string>
    snapshotRevision?: number | null
    width: number
    colorScheme: EColorScheme
    locale: string
    draft?: {widget_yaml?: string; theme_yaml?: string} | null
}

export interface MonitoringExportMutation {
    monitoringExport: MonitoringExportResponse
}

export interface MonitoringExportVariables extends MonitoringGetDashboardVariables {
    widgetId?: string | null
    scope: MonitoringScope
    selectorValues: Record<string, string>
    /** A dashboard export: each widget's picks, by widget id. */
    widgetSelectorValues?: Record<string, Record<string, string>> | null
    snapshotRevision: number
    format: EMonitoringExportFormat
    from?: string | null
    to?: string | null
}

export interface MonitoringValidateConfigQuery {
    monitoringValidateConfig: MonitoringValidateConfigResponse
}

export interface MonitoringSaveConfigMutation {
    monitoringSaveConfig: MonitoringSaveConfigResponse
}

export interface MonitoringResetToPresetMutation {
    monitoringResetToPreset: {generation: number}
}

export interface MonitoringListPresetsQuery {
    monitoringListPresets: {presets: MonitoringPreset[]}
}

export interface MonitoringSetModeMutation {
    monitoringSetMode: {mode: EMonitoringMode; generation: number}
}

export interface MonitoringListConfigQuery {
    monitoringListConfig: {documents: MonitoringConfigDocument[]}
}

export interface MonitoringGetConfigQuery {
    monitoringGetConfig: MonitoringGetConfigResponse
}

export interface MonitoringListHelpdeskIssuesQuery {
    monitoringListHelpdeskIssues: MonitoringListHelpdeskIssuesResponse
}

export interface MonitoringListHelpdeskIssuesVariables {
    electionEventId: string
    electionId?: string | null
    /** A status, or PENDING for every issue not resolved; every issue when absent. */
    status?: EHelpdeskIssueStatus | EHelpdeskIssueFilter.PENDING | null
    limit?: number | null
    offset?: number | null
}

export interface MonitoringRecordHelpdeskIssuesMutation {
    monitoringRecordHelpdeskIssues: {issue_ids: string[]}
}

export interface MonitoringRecordHelpdeskIssuesVariables {
    electionEventId: string
    issues: MonitoringHelpdeskIssueInput[]
}

export interface MonitoringSetHelpdeskIssueStatusMutation {
    monitoringSetHelpdeskIssueStatus: {issue: MonitoringHelpdeskIssue}
}

export interface MonitoringSetHelpdeskIssueStatusVariables {
    electionEventId: string
    issueId: string
    status: EHelpdeskIssueStatus
}
