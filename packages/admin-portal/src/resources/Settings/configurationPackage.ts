// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Applying a complete configuration package (the delivery zip) to the
// caller's tenant: the record the platform keeps in the task row's
// annotations.application, read the way step-cli's apply-configuration-package
// reads it, and the rule for when an application may be submitted.

import {IPermissions} from "@/types/keycloak"

/** The sections in the order the platform applies them. */
export const PACKAGE_SECTIONS = [
    "tenant-configuration",
    "tenant-settings",
    "role-permissions",
    "admin-accounts",
    "trustees",
    "message-templates",
    "messaging-accounts",
    "election-event",
] as const

export type PackageSection = (typeof PACKAGE_SECTIONS)[number]

export type CensusRequirement = "optional" | "required"

export interface PackageRequirements {
    sections: PackageSection[]
    census: CensusRequirement
}

/** Sections a delivery carries only when it has them: never required by default. */
const OPTIONAL_SECTIONS: PackageSection[] = ["message-templates", "messaging-accounts"]

/** Default required sections and census; templates and portable messaging are opt-in. */
export const COMPLETE_DELIVERY: PackageRequirements = {
    sections: PACKAGE_SECTIONS.filter((section) => !OPTIONAL_SECTIONS.includes(section)),
    census: "required",
}

/**
 * What the Settings import starts with: every section required except
 * Trustees and the optional messaging sections. Requirements only say what a
 * package must carry (a strictness check); what is imported is the separate
 * import selection below. Requiring templates or accounts by default would
 * refuse every older package that has none.
 */
export const DEFAULT_REQUIREMENTS: PackageRequirements = {
    sections: COMPLETE_DELIVERY.sections.filter((section) => section !== "trustees"),
    census: COMPLETE_DELIVERY.census,
}

/** The census's name in an import selection: it is imported with the
 * election event's signed zip, never separately. */
export const CENSUS_IMPORT = "census"

/**
 * What the operator chose to import, in apply order. Sent to the platform as
 * `import_sections`; a section left out is neither previewed nor changed and
 * is reported as skipped. Unrelated to PackageRequirements.
 */
export type ImportSelection = PackageSection[]

/** Everything importable except Trustees: registering trustees and their keys
 * is an explicit choice. */
export const DEFAULT_IMPORT: ImportSelection = PACKAGE_SECTIONS.filter(
    (section) => section !== "trustees"
)

/** Sections that cannot be imported without the election event: portable
 * messaging accounts are bound to it, as is the Projects schedule. */
export const NEEDS_EVENT: readonly PackageSection[] = ["messaging-accounts"]

/** Tick or clear one section, keeping apply order and never leaving a
 * section selected without its prerequisite. */
export const toggleImport = (
    selection: ImportSelection,
    section: PackageSection
): ImportSelection => {
    if (selection.includes(section)) {
        const dropped = selection.filter((s) => s !== section)
        return section === "election-event"
            ? dropped.filter((s) => !NEEDS_EVENT.includes(s))
            : dropped
    }
    if (NEEDS_EVENT.includes(section) && !selection.includes("election-event")) return selection
    return PACKAGE_SECTIONS.filter((s) => s === section || selection.includes(s))
}

/** The wire list: section names in apply order, census right after the event. */
export const importSectionNames = (selection: ImportSelection): string[] =>
    PACKAGE_SECTIONS.flatMap((section) =>
        selection.includes(section)
            ? section === "election-event"
                ? [section, CENSUS_IMPORT]
                : [section]
            : []
    )

/** A recorded selection (the wire list), or undefined when none was recorded
 * or it is not one this portal accepts. */
export const readImportSelection = (value: unknown): ImportSelection | undefined => {
    if (!Array.isArray(value) || new Set(value).size !== value.length) return undefined
    const known: readonly unknown[] = [...PACKAGE_SECTIONS, CENSUS_IMPORT]
    if (!value.every((name) => known.includes(name))) return undefined
    const sections = PACKAGE_SECTIONS.filter((section) => value.includes(section))
    return value.includes(CENSUS_IMPORT) === sections.includes("election-event")
        ? sections
        : undefined
}

/** Both absent (an older client: everything carried), or the same sections. */
export const sameImport = (
    a: ImportSelection | undefined,
    b: ImportSelection | undefined
): boolean =>
    a === undefined || b === undefined
        ? a === b
        : a.length === b.length && a.every((section) => b.includes(section))

/**
 * Whether the application also plans the package's signed schedule in
 * Projects (the Gantt). Unlike a requirement this is a choice to import:
 * "skip" reads and changes nothing in Projects.
 */
export type ProjectsChoice = "import" | "skip"

export const DEFAULT_PROJECTS: ProjectsChoice = "import"

/** Importing Projects also needs the operator to manage Projects already;
 * the import never grants it. */
export const mayImportProjects = (
    tenantId: string | null | undefined,
    isAuthorized: (checkSuperAdmin: boolean, tenantId: string | null, role: IPermissions) => boolean
): boolean =>
    !!tenantId &&
    isAuthorized(false, tenantId, IPermissions.TENANT_WRITE) &&
    isAuthorized(false, tenantId, IPermissions.PROJECTS_MANAGE)

/** Every permission the platform's route requires, for preview as for apply. */
export const PACKAGE_PERMISSIONS: IPermissions[] = [
    IPermissions.TENANT_WRITE,
    IPermissions.USER_WRITE,
    IPermissions.ROLE_WRITE,
    IPermissions.TRUSTEE_CREATE,
    IPermissions.TRUSTEE_WRITE,
    IPermissions.ELECTION_EVENT_CREATE,
]

/** Whether the caller holds all of them on the tenant: one missing hides the page. */
export const mayApplyPackages = (
    tenantId: string | null | undefined,
    isAuthorized: (checkSuperAdmin: boolean, tenantId: string | null, role: IPermissions) => boolean
): boolean =>
    !!tenantId &&
    PACKAGE_PERMISSIONS.every((permission) => isAuthorized(false, tenantId, permission))

export type ApplyMode = "preview" | "apply"

export type Outcome = "running" | "previewed" | "applied" | "refused" | "failed" | "unknown"

export interface SectionPreview {
    needsApply: boolean
    changes: unknown
    blockers: string[]
}

export interface SectionView {
    section: string
    members: string[]
    state: string
    preview?: SectionPreview
    /** This run's task for the section: its submission's, or a failed or unsettled one's. */
    taskId?: string
    reconciled?: boolean
    error?: string
    /** True only when a saved messaging submission records a create or replace. */
    messagingWrite?: boolean
    /** Whether any run so far confirmed the section applied. */
    earlierApplied: boolean
    /** Every task begun for the section, by any run, oldest first. */
    submissions: string[]
    /** A submission still not settled. */
    inFlight?: string
}

export interface MemberView {
    /** The nested zip the member is inside, or none for a root member. */
    container?: string
    path: string
    disposition: string
    section?: string
}

export interface ProjectsCounts {
    create: number
    update: number
    unchanged: number
    delete: number
    kept: number
}

/** The record's Projects result (annotations.application.projects). */
export interface ProjectsView {
    choice: ProjectsChoice
    /** not-selected, pending, no-schedule, blocked, needs-timezone, previewed,
     * unchanged, applied, failed, not-previewed (the preview stopped: nothing
     * written) or unknown (a write's result is not known). */
    state: string
    projectId?: string
    projectExists?: boolean
    name?: string
    counts?: ProjectsCounts
    /** Preview: whether applying turns Projects on. Applied: whether it did. */
    enablesPlugin?: boolean
    reason?: string
    errors: string[]
    earlierApplied: boolean
    /** Applied: confirmed from Projects by a later run after a stop. */
    reconciled?: boolean
    /** A Projects write was begun and is not settled yet. */
    inFlight?: boolean
    /** The operator's explicit timezone this run was made with. */
    timezone?: string
    /** The project's timezone as the platform resolved it (preview/unchanged). */
    projectTimezone?: string
    /** Where the platform took that timezone from; absent in older records. */
    timezoneSource?: TimezoneSource
}

/** Where the platform took a project's timezone from (never the browser).
 * `settings-default`: a signed package applied in Settings named no timezone
 * at all, so the platform's default (Asia/Manila) labels the new project. */
export const TIMEZONE_SOURCES = [
    "existing-project",
    "schedule",
    "operator",
    "signed-event-primary",
    "settings-default",
] as const
export type TimezoneSource = (typeof TIMEZONE_SOURCES)[number]

export interface ApplicationView {
    outcome: Outcome | "unknown"
    packageSha256?: string
    mode?: ApplyMode
    members: MemberView[]
    sections: SectionView[]
    blockers: string[]
    /** Absent for a record from before the Projects choice existed. */
    projects?: ProjectsView
    /** The application this run finished the Projects import of. */
    resumedFrom?: string
    /** What the run was asked to import; absent when it imported everything carried. */
    importSections?: ImportSelection
}

const readCounts = (value: unknown): ProjectsCounts | undefined => {
    const counts = asObject(value)
    const number = (key: string) => (Number.isSafeInteger(counts[key]) ? counts[key] : 0)
    return value && typeof value === "object"
        ? {
              create: number("create"),
              update: number("update"),
              unchanged: number("unchanged"),
              delete: number("delete"),
              kept: number("kept"),
          }
        : undefined
}

/** The Projects part of a record, or undefined when it has none. */
export const readProjects = (raw: unknown): ProjectsView | undefined => {
    const record = asObject(raw)
    if (record.choice !== "import" && record.choice !== "skip") return undefined
    const status = asObject(record.status)
    const history = asObject(record.history)
    const recorded = typeof status.state === "string" ? status.state : "unknown"
    // An unknown result of the read-only preview (a Preview or an Apply's
    // preflight) wrote nothing: recorded at the preview step or, in a record
    // from before the step was recorded, with no write marker. Only an
    // unknown write is "not known whether it was imported".
    const state =
        recorded === "unknown" &&
        (status.step === "preview" || (status.step === undefined && history.inFlight !== true))
            ? "not-previewed"
            : recorded
    const preview = asObject(status.preview)
    const result = asObject(status.result)
    const detail = state === "applied" ? result : preview
    return {
        choice: record.choice,
        state,
        projectId: typeof detail.projectId === "string" ? detail.projectId : undefined,
        projectExists:
            typeof preview.projectExists === "boolean" ? preview.projectExists : undefined,
        name: typeof preview.name === "string" ? preview.name : undefined,
        counts: readCounts(detail.counts),
        enablesPlugin:
            state === "applied"
                ? result.enabledPlugin === true
                : state === "previewed"
                  ? preview.pluginEnabled === false && preview.identical !== true
                  : undefined,
        reason: typeof status.reason === "string" ? status.reason : undefined,
        errors: [
            ...(Array.isArray(status.errors) ? status.errors.map(String) : []),
            ...(typeof status.error === "string" ? [status.error] : []),
        ],
        earlierApplied: history.applied === true,
        reconciled: state === "applied" && result.reconciled === true,
        inFlight: history.inFlight === true,
        timezone: typeof record.timezone === "string" ? record.timezone : undefined,
        projectTimezone:
            state !== "applied" && typeof preview.timezone === "string"
                ? preview.timezone
                : undefined,
        timezoneSource:
            state !== "applied" &&
            (TIMEZONE_SOURCES as readonly unknown[]).includes(preview.timezoneSource)
                ? (preview.timezoneSource as TimezoneSource)
                : undefined,
    }
}

/** The Preview found a new project whose signed schedule names no single
 * timezone: the operator chooses one explicitly (never the browser's). */
export const needsProjectsTimezone = (view: ApplicationView | null | undefined): boolean =>
    view?.projects?.choice === "import" && view.projects.state === "needs-timezone"

/** A chosen Projects import that cannot be planned refuses the run: its
 * recorded errors, as blockers. */
const projectsBlockers = (projects: ProjectsView | undefined): string[] =>
    projects?.state === "blocked" || projects?.state === "needs-timezone"
        ? projects.errors.map((error) => `projects: ${error}`)
        : []

/** Every Apply that imports Projects names the operator's exact successful
 * Preview, whatever else the package requires. */
export const projectsPreviewTaskId = (
    mode: ApplyMode,
    projects: ProjectsChoice,
    previewed: PreviewedPackage | null
): string | undefined => (mode === "apply" && projects === "import" ? previewed?.taskId : undefined)

/** A finished Apply whose Projects import committed (or was confirmed
 * committed): the plugin list, navigation and the operator's token must be
 * refreshed so the Gantt is visible without a reload. */
export const projectsBecameAvailable = (
    view: ApplicationView | null | undefined,
    executionStatus: string | null | undefined
): boolean =>
    executionStatus === "SUCCESS" &&
    view?.mode === "apply" &&
    view.outcome === "applied" &&
    view.projects?.choice === "import" &&
    (view.projects.state === "applied" || view.projects.state === "unchanged")

const asObject = (value: unknown): Record<string, any> =>
    value && typeof value === "object" ? (value as Record<string, any>) : {}

export const readPreviouslyApplied = (
    annotations: unknown,
    executionStatus: string | null | undefined
) => {
    const fields = asObject(annotations)
    const receipt = asObject(fields.previouslyApplied)
    const mode: unknown = receipt.mode
    const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i
    if (
        fields.application != null ||
        (mode !== "preview" && mode !== "apply") ||
        (executionStatus !== "SUCCESS" && !(mode === "apply" && executionStatus === "FAILED")) ||
        typeof fields.packageSha256 !== "string" ||
        !/^[0-9a-f]{64}$/.test(fields.packageSha256) ||
        typeof receipt.taskId !== "string" ||
        !uuid.test(receipt.taskId) ||
        typeof receipt.electionEventId !== "string" ||
        !uuid.test(receipt.electionEventId)
    ) {
        return null
    }
    return {
        taskId: receipt.taskId,
        electionEventId: receipt.electionEventId,
        packageSha256: fields.packageSha256,
        mode,
    }
}

/** The record in a task row's annotations, or null while the task has none yet. */
export const readApplication = (annotations: unknown): ApplicationView | null => {
    const record = asObject(asObject(annotations).application)
    if (!record.outcome) {
        return null
    }
    const sections: SectionView[] = (Array.isArray(record.sections) ? record.sections : []).map(
        (raw: unknown) => {
            const section = asObject(raw)
            const status = asObject(section.status)
            const preview = status.preview ? asObject(status.preview) : undefined
            const submission = asObject(status.submission)
            const history = asObject(section.history)
            return {
                section: String(section.section ?? "?"),
                members: Array.isArray(section.members) ? section.members.map(String) : [],
                state: String(status.state ?? "?"),
                preview: preview && {
                    needsApply: preview.needsApply === true,
                    changes: preview.changes,
                    blockers: Array.isArray(preview.blockers) ? preview.blockers.map(String) : [],
                },
                // SectionSubmission is camelCase (taskId); the fields inside a
                // SectionStatus variant keep their Rust name (task_id).
                taskId: submission.taskId ?? status.task_id ?? undefined,
                reconciled: typeof status.reconciled === "boolean" ? status.reconciled : undefined,
                error: typeof status.error === "string" ? status.error : undefined,
                ...(section.section === "messaging-accounts"
                    ? {
                          messagingWrite: [
                              submission,
                              ...(Array.isArray(history.submissions) ? history.submissions : []),
                          ].some((entry: unknown) => {
                              const changes = asObject(asObject(entry).detail).changes
                              return (
                                  Array.isArray(changes) &&
                                  changes.some((item: unknown) => {
                                      const action = asObject(item).action
                                      return action === "create" || action === "replace"
                                  })
                              )
                          }),
                      }
                    : {}),
                earlierApplied: history.applied === true,
                submissions: (Array.isArray(history.submissions) ? history.submissions : [])
                    .map((entry: unknown) => asObject(entry).taskId)
                    .filter((id: unknown): id is string => typeof id === "string"),
                inFlight: typeof history.inFlight === "string" ? history.inFlight : undefined,
            }
        }
    )
    const members: MemberView[] = (
        Array.isArray(asObject(record.coverage).members) ? record.coverage.members : []
    ).map((raw: unknown) => {
        const member = asObject(raw)
        const disposition = asObject(member.disposition)
        return {
            container: typeof member.container === "string" ? member.container : undefined,
            path: String(member.path ?? "?"),
            disposition: String(disposition.kind ?? member.disposition ?? "?"),
            section: disposition.section ? String(disposition.section) : undefined,
        }
    })
    const projects = readProjects(record.projects)
    const importSections = readImportSelection(record.selection)
    return {
        outcome: record.outcome,
        packageSha256: record.packageSha256,
        mode: record.mode,
        members,
        sections,
        blockers: [
            ...sections.flatMap((s) =>
                (s.preview?.blockers ?? []).map((b) => `${s.section}: ${b}`)
            ),
            ...projectsBlockers(projects),
        ],
        ...(projects ? {projects} : {}),
        ...(typeof record.resumedFrom === "string" ? {resumedFrom: record.resumedFrom} : {}),
        ...(importSections ? {importSections} : {}),
    }
}

export interface ManagedPreviewBinding {
    sha256: string
    generation: string
    requiredApprovals: number
}

/** Only the completed Preview's own, server-persisted trust and import plan
 * can authorize confirmation. Never substitute the roster observed at upload. */
export const readManagedPreview = (
    annotations: unknown,
    tenantId: string,
    requirements: PackageRequirements
): ManagedPreviewBinding | null => {
    const record = asObject(asObject(annotations).application)
    if (
        record.format !== "sequent.package-application/1" ||
        record.tenantId !== tenantId ||
        record.mode !== "preview" ||
        record.outcome !== "previewed"
    )
        return null
    const binding = asObject(record.managedRosterBinding)
    const plan = asObject(record.managedRequirements)
    if (
        typeof binding.sha256 !== "string" ||
        !/^[0-9a-f]{64}$/.test(binding.sha256) ||
        !Number.isSafeInteger(binding.generation) ||
        binding.generation < 1 ||
        !Number.isSafeInteger(binding.requiredApprovals) ||
        binding.requiredApprovals < 1 ||
        !Array.isArray(plan.sections) ||
        new Set(plan.sections).size !== plan.sections.length ||
        !sameRequirements({sections: plan.sections, census: plan.census}, requirements)
    )
        return null
    return {
        sha256: binding.sha256,
        generation: String(binding.generation),
        requiredApprovals: binding.requiredApprovals,
    }
}

/**
 * Whether a section's preview proposes a change: what the Apply confirmation
 * lists and what the page counts. Messaging accounts also counts for its
 * account changes (a portable replacement, for one), even when needsApply is unset.
 */
export const proposesChange = (section: SectionView): boolean =>
    !!section.preview?.needsApply ||
    (section.section === "messaging-accounts" && changeEntries(section.preview?.changes).length > 0)

/** How many sections a preview would change. */
export const sectionsToChange = (view: ApplicationView): number =>
    view.sections.filter(proposesChange).length

export type PortablePreviewState = "not-needed" | "matched" | "unavailable"

/** The receiving task must bind portable declarations to the operator's exact
 * successful Preview even where the signing roster itself is not managed. */
export const readPortablePreview = (
    annotations: unknown,
    tenantId: string,
    requirements: PackageRequirements
): PortablePreviewState => {
    const record = asObject(asObject(annotations).application)
    const sections = asObject(asObject(record.coverage).sections)
    if (asObject(sections["messaging-accounts"]).state !== "present") return "not-needed"
    const plan = asObject(record.managedRequirements)
    if (
        record.format !== "sequent.package-application/1" ||
        record.tenantId !== tenantId ||
        record.mode !== "preview" ||
        record.outcome !== "previewed" ||
        typeof record.messagingPlanSha256 !== "string" ||
        !/^[0-9a-f]{64}$/.test(record.messagingPlanSha256) ||
        !Array.isArray(plan.sections) ||
        new Set(plan.sections).size !== plan.sections.length ||
        !sameRequirements({sections: plan.sections, census: plan.census}, requirements)
    )
        return "unavailable"
    return "matched"
}

export interface PreviewedPackage {
    tenantId: string
    documentId: string
    requirements: PackageRequirements
    view: ApplicationView
    taskId?: string
    /** Authenticated digest of the uploaded document this finished task previewed. */
    encryptedPayloadSha256?: string
    managedBinding?: ManagedPreviewBinding | null
    portablePreview?: PortablePreviewState
    /** The Projects choice this preview was made with; absent is "skip". */
    projects?: ProjectsChoice
    /** The explicit Projects timezone this preview was made with, if any. */
    projectsTimezone?: string | null
    /** The import selection this preview was made with; absent is none sent. */
    importSections?: ImportSelection
}

export const sameRequirements = (a: PackageRequirements, b: PackageRequirements): boolean =>
    a.census === b.census &&
    a.sections.length === b.sections.length &&
    a.sections.every((section) => b.sections.includes(section))

/**
 * Whether the previewed package is the one whose SHA-256 the operator entered.
 * No entered digest is no check; the record's packageSha256 is the digest of
 * the bytes the platform read.
 */
export const shaMatches = (
    view: ApplicationView,
    expectedSha: string | null | undefined
): boolean => !expectedSha || view.packageSha256?.toLowerCase() === expectedSha.toLowerCase()

/**
 * An application is offered only for the document and requirements that were
 * just previewed, when that preview finished with nothing blocking it and, if
 * the operator entered a SHA-256, the platform read exactly that package.
 */
export const mayApply = (
    previewed: PreviewedPackage | null,
    tenantId: string | null | undefined,
    documentId: string | null,
    requirements: PackageRequirements,
    expectedSha?: string | null,
    projects?: ProjectsChoice,
    projectsTimezone?: string | null,
    importSections?: ImportSelection
): boolean =>
    !!previewed &&
    previewed.tenantId === tenantId &&
    previewed.documentId === documentId &&
    sameRequirements(previewed.requirements, requirements) &&
    // Another Projects choice, or another timezone decision, is not what was
    // previewed.
    (projects === undefined || (previewed.projects ?? "skip") === projects) &&
    (projects !== "import" ||
        projectsTimezone === undefined ||
        (previewed.projectsTimezone ?? null) === (projectsTimezone ?? null)) &&
    // Nor another import selection: the platform refuses it too.
    (importSections === undefined || sameImport(previewed.importSections, importSections)) &&
    previewed.view.outcome === "previewed" &&
    previewed.view.blockers.length === 0 &&
    shaMatches(previewed.view, expectedSha)

/** Whether a task's status is final: it will not change again. */
export const isFinished = (executionStatus: string | null | undefined): boolean =>
    executionStatus === "SUCCESS" || executionStatus === "FAILED" || executionStatus === "CANCELLED"

/**
 * The last line of a task row's log. A task that stops before it saves a
 * record (rejected signature, a missing document, another application on the
 * tenant) leaves its reason only there, with annotations `{document_id: null}`.
 */
export const lastLogLine = (logs: unknown): string | undefined => {
    const entries = Array.isArray(logs) ? logs : []
    const last = asObject(entries[entries.length - 1])
    return typeof last.log_text === "string" ? last.log_text : undefined
}

/** The submission a page is following, kept so a reload resumes it. */
export interface ActiveSubmission {
    taskId: string
    /** Operator who submitted the task; older recalled entries do not trigger election refresh. */
    actor?: string
    electionsRefreshed?: boolean
    mode: ApplyMode
    documentId: string
    requirements: PackageRequirements
    /** Whether Projects was chosen; absent (an older entry) is "skip". */
    projects?: ProjectsChoice
    /** The operator's explicit Projects timezone, if they chose one. */
    projectsTimezone?: string | null
    /** The import selection sent; absent when none was (an older entry, or a
     * continuation of a run that recorded none). */
    importSections?: ImportSelection
    /** The SHA-256 the operator entered for the upload, if any. */
    expectedSha?: string | null
    /** Whether the exact SHA is from authenticated encrypted delivery. */
    encryptedPayloadSha256?: string
    /** The stopped Apply task this Preview continues, when it is a recovery. */
    recoveryOf?: string
}

/** Recorded reasons for a terminal refusal; this is never an eligible preview. */
export const readRefusedPreview = (
    task: {id: string; execution_status?: string | null; annotations?: unknown} | null | undefined,
    submitted: Pick<ActiveSubmission, "taskId" | "mode"> | null | undefined
) => {
    if (
        !task ||
        submitted?.mode !== "preview" ||
        task.id !== submitted.taskId ||
        task.execution_status !== "FAILED"
    ) {
        return null
    }
    const view = readApplication(task.annotations)
    if (view?.mode !== "preview" || view.outcome !== "refused") return null
    const coverage = asObject(asObject(asObject(task.annotations).application).coverage)
    return {
        blockers: [
            ...view.sections.flatMap(({section, state, preview}) =>
                state === "blocked"
                    ? (preview?.blockers ?? []).map((reason) => `${section}: ${reason}`)
                    : []
            ),
            ...projectsBlockers(view.projects),
        ],
        missingSections: view.sections
            .filter(({state}) => state === "missing")
            .map(({section}) => section),
        censusMissing: asObject(coverage.census).state === "missing",
    }
}

/** The receiver's safe options for this rejected Preview. A previous task
 * is not a new authorization and these options are never saved in the browser.
 */
export const readPackageRetry = (
    annotations: unknown,
    tenantId: string,
    submitted: ActiveSubmission
): {requirements: PackageRequirements; packageSha256: string} | null => {
    const row = asObject(annotations)
    const hint = asObject(row.packageRetry)
    const plan = asObject(hint.requirements)
    const digest = hint.packageSha256
    if (
        row.application ||
        row.previouslyApplied ||
        hint.tenantId !== tenantId ||
        typeof digest !== "string" ||
        !/^[0-9a-f]{64}$/.test(digest) ||
        [submitted.encryptedPayloadSha256, submitted.expectedSha].some(
            (expected) =>
                !!expected && (typeof expected !== "string" || expected.toLowerCase() !== digest)
        ) ||
        !submitted.requirements ||
        !Array.isArray(submitted.requirements.sections) ||
        !Array.isArray(plan.sections) ||
        plan.sections.some((section) => !PACKAGE_SECTIONS.includes(section)) ||
        new Set(plan.sections).size !== plan.sections.length ||
        (plan.census !== "required" && plan.census !== "optional")
    )
        return null
    const requirements: PackageRequirements = {
        sections: PACKAGE_SECTIONS.filter((section) => plan.sections.includes(section)),
        census: plan.census,
    }
    return sameRequirements(requirements, submitted.requirements)
        ? null
        : {requirements, packageSha256: digest}
}

const storageKey = (tenantId: string) => `configurationPackage.active.${tenantId}`

/** Remember the submission for this tenant in this browser session. */
export const rememberSubmission = (tenantId: string, submission: ActiveSubmission): void => {
    try {
        sessionStorage.setItem(storageKey(tenantId), JSON.stringify(submission))
    } catch {
        // Without storage the page still works; a reload just loses the task.
    }
}

/** The submission this tenant's page was following before a reload, if any. */
export const recalledSubmission = (
    tenantId: string | null | undefined
): ActiveSubmission | null => {
    if (!tenantId) {
        return null
    }
    try {
        const raw = sessionStorage.getItem(storageKey(tenantId))
        const value = raw ? JSON.parse(raw) : null
        return value && typeof value.taskId === "string" && typeof value.documentId === "string"
            ? (value as ActiveSubmission)
            : null
    } catch {
        return null
    }
}

/** Stop following this tenant's submission: nothing is cancelled or resubmitted. */
export const forgetSubmission = (tenantId: string): void => {
    try {
        sessionStorage.removeItem(storageKey(tenantId))
    } catch {
        // Nothing stored, nothing to forget.
    }
}

const names = (value: unknown): string[] =>
    Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : []

const changeEntries = (changes: unknown): unknown[] =>
    Array.isArray(changes) ? changes : changes ? [changes] : []

const isPortableReference = (value: unknown): value is string =>
    typeof value === "string" && /^package:[a-z0-9-]+$/.test(value)

export const hasPortableReplacement = (changes: unknown): boolean =>
    changeEntries(changes).some((raw) => {
        const change = asObject(raw)
        return isPortableReference(change.reference) && change.action === "replace"
    })

export const keepProviderReferences = (changes: unknown): string[] =>
    changeEntries(changes).flatMap((raw) => {
        const change = asObject(raw)
        return change.action === "replace" &&
            change.keep_provider === true &&
            isPortableReference(change.reference)
            ? [change.reference]
            : []
    })

/**
 * One readable line per proposed change of a section's preview: what it
 * names (a field, group, username, trustee or event), the action, and the
 * keys, roles or files involved. Built from an allow-list, so a value the
 * platform did not mean as a name (a setting's value, a record) is never
 * shown; a display name's old and new text are the only values shown.
 */
export const changeLines = (changes: unknown, replaceLabel = "replace"): string[] => {
    return changeEntries(changes).map((raw) => {
        const change = asObject(raw)
        const reference = change.reference
        if (
            isPortableReference(reference) &&
            (change.action === "create" || change.action === "reuse" || change.action === "replace")
        ) {
            const provider =
                typeof change.provider === "string" &&
                [
                    "AWS_SES",
                    "AWS_SNS",
                    "VIBER_INFOBIP",
                    "WHATSAPP_CLOUD_API",
                    "MESSENGER_SEND_API",
                ].includes(change.provider)
                    ? change.provider
                    : null
            const channel =
                typeof change.channel === "string" && /^[A-Z_]{2,24}$/.test(change.channel)
                    ? change.channel
                    : null
            const action = change.action === "replace" ? replaceLabel : change.action
            return [safeText(reference), action, channel, provider].filter(Boolean).join(" · ")
        }
        const subject = ["field", "username", "group", "name", "electionEventId", "externalId"]
            .map((key) => change[key])
            .filter((v): v is string => typeof v === "string")
            .join(" / ")
        const parts: string[] = []
        if (subject) parts.push(subject)
        if (typeof change.action === "string") parts.push(change.action)
        const listed: Array<[string, string[]]> = [
            ["keys", names(change.keys)],
            ["add", names(change.add)],
            ["remove", names(change.remove)],
            ["files", names(change.files)],
        ]
        for (const [label, values] of listed) {
            if (values.length) parts.push(`${label}: ${values.join(", ")}`)
        }
        if (typeof change.censusSize === "number") parts.push(`census: ${change.censusSize}`)
        // What the importer warns about without blocking, such as a file from a
        // different major version (meta#14760): said on the line, not dropped.
        const warnings = names(change.warnings)
        if (warnings.length) parts.push(`warning: ${warnings.map(safeText).join("; ")}`)
        if (Array.isArray(change.pendingMessaging)) {
            for (const rawMessaging of change.pendingMessaging) {
                const {channel, purposes} = asObject(rawMessaging)
                const pending = names(purposes).filter(
                    (purpose) => purpose === "OTP" || purpose === "NOTICE"
                )
                if (
                    typeof channel === "string" &&
                    /^[A-Z_]{2,24}$/.test(channel) &&
                    pending.length
                ) {
                    parts.push(
                        `${channel}: ${pending.join(", ")} disabled pending provider verification`
                    )
                }
            }
        }
        if (
            change.field === "displayName" &&
            (typeof change.to === "string" || change.to === null)
        ) {
            parts.push(`${String(change.from ?? "—")} → ${String(change.to ?? "—")}`)
        }
        return parts.join(" · ") || "—"
    })
}

const SECRET_LIKE = /[A-Za-z0-9+/=_-]{32,}/g
const MAX_TEXT = 300

/**
 * Text from the platform, safe to show: long token-like runs (keys, hashes,
 * secrets) redacted, and the length bounded so a raw record is never echoed.
 */
export const safeText = (text: string): string => {
    const redacted = text.replace(SECRET_LIKE, "[redacted]")
    return redacted.length > MAX_TEXT ? `${redacted.slice(0, MAX_TEXT)}…` : redacted
}
