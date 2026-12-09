/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    COMPLETE_DELIVERY,
    DEFAULT_IMPORT,
    DEFAULT_PROJECTS,
    DEFAULT_REQUIREMENTS,
    PACKAGE_PERMISSIONS,
    PACKAGE_SECTIONS,
    type PackageSection,
    type PreviewedPackage,
    changeLines,
    importSectionNames,
    readImportSelection,
    sameImport,
    toggleImport,
    hasPortableReplacement,
    isFinished,
    lastLogLine,
    mayApply,
    mayApplyPackages,
    mayImportProjects,
    needsProjectsTimezone,
    projectsBecameAvailable,
    projectsPreviewTaskId,
    readApplication,
    readProjects,
    readRefusedPreview,
    recalledSubmission,
    rememberSubmission,
    safeText,
    sectionsToChange,
    shaMatches,
} from "./configurationPackage"
import {record, refusedPreview} from "./configurationPackage.fixture"

describe("reading the platform's application record", () => {
    it("is null until the task has one", () => {
        expect(readApplication(null)).toBeNull()
        expect(readApplication({})).toBeNull()
    })

    it("reads sections, members, task ids, reconciliation and blockers", () => {
        const view = readApplication(record("applied"))!
        expect(view.outcome).toBe("applied")
        expect(view.members.map((m) => m.path)).toEqual([
            "tenant_platform-t1.json",
            "manifest.json",
            "export_voters-e1.csv",
        ])
        expect(view.members[0]).toMatchObject({
            disposition: "applied",
            section: "tenant-configuration",
        })
        expect(view.sections.map((s) => [s.section, s.state, s.taskId, s.reconciled])).toEqual([
            ["tenant-configuration", "applied", "task-tc", true],
            ["election-event", "applied", "task-ev", false],
        ])
        const blocked = readApplication(record("previewed", ["unknown role x"]))!
        expect(blocked.blockers).toEqual(["tenant-configuration: unknown role x"])
        expect(sectionsToChange(readApplication(record("previewed"))!)).toBe(1)
    })

    it("reads a failed or unsettled variant's task_id, as serde writes it", () => {
        expect(readApplication(record("failed"))!.sections[1]).toMatchObject({
            state: "failed",
            error: "import failed",
            taskId: "task-ev",
        })
        expect(readApplication(record("unknown"))!.sections[0]).toMatchObject({
            state: "unknown",
            taskId: "task-run",
            inFlight: "task-run",
        })
    })

    it("keeps what earlier runs applied", () => {
        const refused = readApplication(record("refused"))!
        expect(refused.sections[0]).toMatchObject({
            state: "unchanged",
            earlierApplied: true,
            submissions: ["task-earlier"],
        })
        expect(refused.sections[1].earlierApplied).toBe(false)
    })
})

describe("reading a refused preview for display only", () => {
    const followed = {taskId: "task-a", mode: "preview"} as const
    const refused = {
        id: followed.taskId,
        execution_status: "FAILED",
        annotations: refusedPreview(["Unknown role"], {missingTrustees: true, missingCensus: true}),
    }
    it("reads blockers with missing sections and census from the current FAILED/refused preview", () => {
        expect(readRefusedPreview(refused, followed)).toEqual({
            blockers: ["tenant-configuration: Unknown role"],
            missingSections: ["trustees"],
            censusMissing: true,
        })
    })
    it("does not invent a reason for an underspecified refusal", () => {
        expect(readRefusedPreview({...refused, annotations: refusedPreview([])}, followed)).toEqual(
            {blockers: [], missingSections: [], censusMissing: false}
        )
    })
    it.each(["needs-timezone", "blocked"])(
        "reads the recorded Projects errors when Projects alone (%s) refused the preview",
        (state) => {
            const {application} = refusedPreview([])
            const annotations = {
                application: {
                    ...application,
                    projects: {
                        choice: "import",
                        status: {state, errors: ["The schedule doesn't name a single timezone"]},
                    },
                },
            }
            expect(readRefusedPreview({...refused, annotations}, followed)).toEqual({
                blockers: ["projects: The schedule doesn't name a single timezone"],
                missingSections: [],
                censusMissing: false,
            })
        }
    )
    it.each([
        ["a different row", {id: "other"}],
        ["an unfinished row", {execution_status: "IN_PROGRESS"}],
        ["a contradictory success row", {execution_status: "SUCCESS"}],
        ["a refused apply", {annotations: record("refused")}],
        ["an unsettled outcome", {annotations: record("unknown")}],
    ])("does not classify %s as a refused preview", (_, update) => {
        expect(readRefusedPreview({...refused, ...update}, followed)).toBeNull()
    })
    it("does not classify an apply submission as a refused preview", () => {
        expect(readRefusedPreview(refused, {...followed, mode: "apply"})).toBeNull()
    })
})

describe("when an application may be submitted", () => {
    const view = readApplication(record("previewed"))!
    const previewed = {tenantId: "t1", documentId: "doc-1", requirements: COMPLETE_DELIVERY, view}

    it("only after a preview without blockers, of the same tenant, document and requirements", () => {
        expect(mayApply(null, "t1", "doc-1", COMPLETE_DELIVERY)).toBe(false)
        expect(mayApply(previewed, "t1", "doc-1", COMPLETE_DELIVERY)).toBe(true)
        expect(mayApply(previewed, "t2", "doc-1", COMPLETE_DELIVERY)).toBe(false)
        expect(mayApply(previewed, "t1", "doc-2", COMPLETE_DELIVERY)).toBe(false)
        expect(mayApply(previewed, "t1", "doc-1", {...COMPLETE_DELIVERY, census: "optional"})).toBe(
            false
        )
        expect(
            mayApply(previewed, "t1", "doc-1", {
                ...COMPLETE_DELIVERY,
                sections: COMPLETE_DELIVERY.sections.slice(1),
            })
        ).toBe(false)
        const blocked = {...previewed, view: readApplication(record("previewed", ["x"]))!}
        expect(mayApply(blocked, "t1", "doc-1", COMPLETE_DELIVERY)).toBe(false)
        const refused = {...previewed, view: readApplication(record("refused"))!}
        expect(mayApply(refused, "t1", "doc-1", COMPLETE_DELIVERY)).toBe(false)
    })

    it("only with every permission the route requires, on the tenant", () => {
        expect(mayApplyPackages("t1", () => true)).toBe(true)
        for (const missing of PACKAGE_PERMISSIONS) {
            expect(mayApplyPackages("t1", (_, __, role) => role !== missing)).toBe(false)
        }
        expect(mayApplyPackages(null, () => true)).toBe(false)
    })
})

describe("the submission a reload resumes", () => {
    beforeEach(() => sessionStorage.clear())

    it("is kept per tenant", () => {
        const active = {
            taskId: "task-1",
            mode: "apply" as const,
            documentId: "doc-1",
            requirements: COMPLETE_DELIVERY,
        }
        rememberSubmission("t1", active)
        expect(recalledSubmission("t1")).toEqual(active)
        expect(recalledSubmission("t2")).toBeNull()
        expect(recalledSubmission(null)).toBeNull()
        sessionStorage.setItem("configurationPackage.active.t3", "{not json")
        expect(recalledSubmission("t3")).toBeNull()
    })
})

// Records windmill's own code serialized (configuration_package_apply_tests.rs
// the_admin_portal_fixture_is_what_the_task_records), not written by hand.
// eslint-disable-next-line @typescript-eslint/no-var-requires
const golden: Record<string, unknown> = require("./configurationPackage.golden.json")

describe("records as the platform serializes them", () => {
    const read = (name: string) => readApplication({application: golden[name]})!
    const states = (name: string) => read(name).sections.map((s) => [s.section, s.state, s.taskId])

    it("reads every outcome", () => {
        for (const name of ["applied", "previewed", "refused", "failed", "unknown", "submitting"]) {
            expect(read(name).outcome).toBe(name === "submitting" ? "running" : name)
            expect(read(name).sections).toHaveLength(8)
            expect(states(name)).toContainEqual(["messaging-accounts", "not-included", undefined])
        }
    })

    it("takes a submission's taskId", () => {
        expect(states("applied")).toEqual(
            [
                "tenant-configuration",
                "tenant-settings",
                "role-permissions",
                "admin-accounts",
                "trustees",
                "message-templates",
                "messaging-accounts",
                "election-event",
            ].map((section) =>
                section === "messaging-accounts"
                    ? [section, "not-included", undefined]
                    : [section, "applied", expect.stringMatching(/^task-/)]
            )
        )
        expect(read("applied").sections[0].submissions).toEqual(["task-TenantConfiguration"])
    })

    it("takes the task_id inside a failed, unknown or submitting status", () => {
        expect(states("failed")[3]).toEqual(["admin-accounts", "failed", "task-AdminAccounts"])
        expect(states("unknown")).toContainEqual([
            "election-event",
            "unknown",
            "task-ElectionEvent",
        ])
        expect(read("submitting").sections.find((s) => s.state === "submitting")?.taskId).toBe(
            "task-TenantConfiguration"
        )
    })

    it("reads a refusal's blocker and keeps a previewed run applicable", () => {
        expect(read("refused").blockers).toEqual(["role-permissions: unknown role"])
        expect(read("previewed").blockers).toEqual([])
        expect(
            read("previewed")
                .sections.filter((s) => s.section !== "messaging-accounts")
                .every((s) => s.preview?.needsApply)
        ).toBe(true)
    })

    it("reads nested members with their container and disposition", () => {
        const member = read("applied").members.find((m) => m.path === "admin_users.csv")
        expect(member).toEqual({
            container: "admin_portal_settings.zip",
            path: "admin_users.csv",
            disposition: "applied",
            section: "admin-accounts",
        })
    })
})

describe("finished tasks", () => {
    it("include a CANCELLED one", () => {
        expect(isFinished("CANCELLED")).toBe(true)
        expect(isFinished("FAILED")).toBe(true)
        expect(isFinished("SUCCESS")).toBe(true)
        expect(isFinished("IN_PROGRESS")).toBe(false)
        expect(isFinished(undefined)).toBe(false)
    })

    it("read a record-less failure's reason from the last log line", () => {
        expect(
            lastLogLine([
                {created_date: "a", log_text: "Task started"},
                {created_date: "b", log_text: "Error: document not found"},
            ])
        ).toBe("Error: document not found")
        expect(lastLogLine(null)).toBeUndefined()
    })
})

describe("the entered SHA-256", () => {
    const view = readApplication({application: golden.previewed})!
    const previewedPackage = {
        tenantId: "t1",
        documentId: "doc",
        requirements: COMPLETE_DELIVERY,
        view,
    }

    it("must be the package the platform read, compared in any case", () => {
        expect(shaMatches(view, null)).toBe(true)
        expect(shaMatches(view, "AE".repeat(32))).toBe(true)
        expect(shaMatches(view, "ff".repeat(32))).toBe(false)
        expect(mayApply(previewedPackage, "t1", "doc", COMPLETE_DELIVERY, "ae".repeat(32))).toBe(
            true
        )
        expect(mayApply(previewedPackage, "t1", "doc", COMPLETE_DELIVERY, "ff".repeat(32))).toBe(
            false
        )
    })
})

describe("proposed changes", () => {
    it("says an event's version warning on its line instead of dropping it", () => {
        // configuration_package_target.rs: a different major version does not
        // block the event (meta#14760); the preview names it.
        expect(
            changeLines([
                {
                    electionEventId: "e1",
                    action: "import",
                    censusSize: 3,
                    warnings: [
                        "the file was exported by version v10.0.0, a different major version",
                    ],
                },
            ])
        ).toEqual([
            "e1 · import · census: 3 · warning: the file was exported by version v10.0.0, a different major version",
        ])
    })

    it("name what each section's preview would change, in the platform's own shapes", () => {
        // configuration_package_sections.rs: tenant settings, roles, admins,
        // the tenant record, trustees and the event.
        expect(
            changeLines([
                {field: "displayName", action: "update", from: "Old", to: "New"},
                {field: "localizationTexts", action: "update"},
            ])
        ).toEqual(["displayName · update · Old → New", "localizationTexts · update"])
        expect(
            changeLines([
                {group: "admin", action: "update", add: ["tenant-write"], remove: ["tally"]},
                {group: "auditor", action: "create", add: ["election-event-read"], remove: []},
            ])
        ).toEqual([
            "admin · update · add: tenant-write · remove: tally",
            "auditor · create · add: election-event-read",
        ])
        expect(changeLines([{username: "operator.one", group: "admin", action: "create"}])).toEqual(
            ["operator.one / admin · create"]
        )
        expect(changeLines([{field: "settings", action: "update", keys: ["i18n"]}])).toEqual([
            "settings · update · keys: i18n",
        ])
        expect(changeLines([{name: "trustee-a", action: "register"}])).toEqual([
            "trustee-a · register",
        ])
        expect(changeLines([{electionEventId: "e1", action: "import", censusSize: 80}])).toEqual([
            "e1 · import · census: 80",
        ])
        expect(
            changeLines([
                {electionEventId: "e1", action: "import", externalId: "ov-2028", role: "official"},
                {
                    electionEventId: "e2",
                    action: "import",
                    externalId: "ov-2028-tfl",
                    role: "final-test",
                },
            ])
        ).toEqual(["e1 / ov-2028 · import", "e2 / ov-2028-tfl · import"])
        expect(changeLines({files: ["tenant_platform-t1.json"]})).toEqual([
            "files: tenant_platform-t1.json",
        ])
    })

    it("never show a value that is not a name", () => {
        const lines = changeLines([
            {
                field: "settings",
                action: "update",
                keys: ["gapi_key"],
                value: {private_key: "-----BEGIN PRIVATE KEY-----"},
                password: "hunter2",
            },
        ])
        expect(lines).toEqual(["settings · update · keys: gapi_key"])
        expect(lines.join()).not.toContain("hunter2")
        expect(lines.join()).not.toContain("PRIVATE")
    })
})

describe("the Settings defaults and the Projects choice", () => {
    it("requires every non-optional section except Trustees, and imports Projects", () => {
        expect(DEFAULT_REQUIREMENTS.sections).toEqual(
            COMPLETE_DELIVERY.sections.filter((section) => section !== "trustees")
        )
        expect(DEFAULT_REQUIREMENTS.census).toBe("required")
        expect(COMPLETE_DELIVERY.sections).toContain("trustees")
        expect(DEFAULT_PROJECTS).toBe("import")
    })

    it("is offered only with tenant-write and projects-manage, which it never grants", () => {
        const holding =
            (...held: string[]) =>
            (_: boolean, tenant: string | null, permission: string) =>
                tenant === "t1" && held.includes(permission)
        expect(mayImportProjects("t1", holding("tenant-write", "projects-manage") as any)).toBe(
            true
        )
        expect(mayImportProjects("t1", holding("tenant-write") as any)).toBe(false)
        expect(mayImportProjects("t1", holding("projects-manage") as any)).toBe(false)
        expect(mayImportProjects("t2", holding("tenant-write", "projects-manage") as any)).toBe(
            false
        )
        expect(mayImportProjects(null, () => true)).toBe(false)
    })

    it("applies only with the Projects choice that was previewed", () => {
        const view = readApplication(record("previewed"))!
        const previewed = {
            tenantId: "t1",
            documentId: "doc-1",
            requirements: DEFAULT_REQUIREMENTS,
            projects: "import" as const,
            view,
        }
        expect(mayApply(previewed, "t1", "doc-1", DEFAULT_REQUIREMENTS, null, "import")).toBe(true)
        expect(mayApply(previewed, "t1", "doc-1", DEFAULT_REQUIREMENTS, null, "skip")).toBe(false)
        // A preview from before the choice existed chose none.
        const legacy = {...previewed, projects: undefined}
        expect(mayApply(legacy, "t1", "doc-1", DEFAULT_REQUIREMENTS, null, "import")).toBe(false)
        expect(mayApply(legacy, "t1", "doc-1", DEFAULT_REQUIREMENTS, null, "skip")).toBe(true)
    })

    it("binds the explicit timezone decision of the Preview to the Apply", () => {
        const view = readApplication(record("previewed"))!
        const previewed = {
            tenantId: "t1",
            documentId: "doc-1",
            requirements: DEFAULT_REQUIREMENTS,
            projects: "import" as const,
            projectsTimezone: "Asia/Manila",
            view,
            taskId: "preview-task",
        }
        const apply = (zone: string | null) =>
            mayApply(previewed, "t1", "doc-1", DEFAULT_REQUIREMENTS, null, "import", zone)
        expect(apply("Asia/Manila")).toBe(true)
        expect(apply("Europe/Madrid")).toBe(false)
        expect(apply(null)).toBe(false)
        // Every Apply importing Projects names its Preview; a Skip does not.
        expect(projectsPreviewTaskId("apply", "import", previewed)).toBe("preview-task")
        expect(projectsPreviewTaskId("apply", "skip", previewed)).toBeUndefined()
        expect(projectsPreviewTaskId("preview", "import", previewed)).toBeUndefined()
        expect(projectsPreviewTaskId("apply", "import", null)).toBeUndefined()
    })

    it("asks for a timezone only when the Preview needs one, and that refuses the run", () => {
        const needs = record("previewed") as any
        needs.application.projects = {
            choice: "import",
            status: {state: "needs-timezone", errors: ["Choose the project's timezone"]},
        }
        const view = readApplication(needs)!
        expect(needsProjectsTimezone(view)).toBe(true)
        expect(view.blockers).toEqual(["projects: Choose the project's timezone"])
        expect(needsProjectsTimezone(readApplication(record("previewed")))).toBe(false)
        expect(needsProjectsTimezone(null)).toBe(false)
    })

    it("refreshes plugins and claims only after a successful Apply that imported Projects", () => {
        const applied = record("applied") as any
        applied.application.mode = "apply"
        applied.application.projects = {
            choice: "import",
            status: {
                state: "applied",
                result: {projectId: "p", enabledPlugin: true, source: {}, counts: {}},
            },
        }
        const view = readApplication(applied)
        expect(projectsBecameAvailable(view, "SUCCESS")).toBe(true)
        expect(projectsBecameAvailable(view, "FAILED")).toBe(false)
        expect(projectsBecameAvailable(view, "IN_PROGRESS")).toBe(false)
        // Opted out, refused for missing rights, or nothing to plan: no refresh.
        for (const projects of [
            {choice: "skip", status: {state: "not-selected"}},
            {choice: "import", status: {state: "blocked", errors: ["needs projects-manage"]}},
            {choice: "import", status: {state: "no-schedule", reason: "none"}},
        ]) {
            applied.application.projects = projects
            expect(projectsBecameAvailable(readApplication(applied), "SUCCESS")).toBe(false)
        }
        // A Preview never refreshes.
        const previewed = readApplication(record("previewed"))
        expect(projectsBecameAvailable(previewed, "SUCCESS")).toBe(false)
    })

    it("reads a reconciled import and an unsettled write honestly", () => {
        expect(
            readProjects({
                choice: "import",
                status: {
                    state: "applied",
                    result: {projectId: "p", enabledPlugin: false, reconciled: true, counts: {}},
                },
                history: {applied: true, inFlight: false},
                timezone: "UTC",
            })
        ).toMatchObject({reconciled: true, inFlight: false, timezone: "UTC", enablesPlugin: false})
        expect(
            readProjects({
                choice: "import",
                status: {state: "previewed", preview: {}},
                history: {inFlight: true},
            })
        ).toMatchObject({inFlight: true, reconciled: false})
    })

    it("imports everything but Trustees by default, apart from the requirements", () => {
        expect(DEFAULT_IMPORT).toEqual(PACKAGE_SECTIONS.filter((s) => s !== "trustees"))
        // Optional messaging is imported, yet never required of older packages.
        expect(DEFAULT_IMPORT).toContain("message-templates")
        expect(DEFAULT_IMPORT).toContain("messaging-accounts")
        expect(DEFAULT_REQUIREMENTS.sections).not.toContain("message-templates")
        expect(DEFAULT_REQUIREMENTS.sections).not.toContain("messaging-accounts")
        expect(importSectionNames(DEFAULT_IMPORT)).toEqual([
            "tenant-configuration",
            "tenant-settings",
            "role-permissions",
            "admin-accounts",
            "message-templates",
            "messaging-accounts",
            "election-event",
            "census",
        ])
    })

    it("keeps prerequisites when a section is ticked or cleared", () => {
        const withoutEvent = toggleImport(DEFAULT_IMPORT, "election-event")
        expect(withoutEvent).not.toContain("election-event")
        expect(withoutEvent).not.toContain("messaging-accounts")
        expect(importSectionNames(withoutEvent)).not.toContain("census")
        // Messaging accounts cannot be ticked without the event.
        expect(toggleImport(withoutEvent, "messaging-accounts")).toEqual(withoutEvent)
        // Ticking keeps apply order.
        expect(toggleImport(DEFAULT_IMPORT, "trustees")).toEqual([...PACKAGE_SECTIONS])
    })

    it("reads a recorded selection strictly and never widens a malformed one", () => {
        expect(readImportSelection(undefined)).toBeUndefined()
        expect(readImportSelection(importSectionNames(DEFAULT_IMPORT))).toEqual(DEFAULT_IMPORT)
        for (const bad of [
            ["trustee"],
            ["tenant-settings", "tenant-settings"],
            ["election-event"],
            ["census"],
            "tenant-settings",
        ]) {
            expect(readImportSelection(bad)).toBeUndefined()
        }
        expect(readImportSelection([])).toEqual([])
    })

    it("applies only with the import selection that was previewed", () => {
        const view = readApplication(record("previewed"))!
        const previewed: PreviewedPackage = {
            tenantId: "t1",
            documentId: "doc-1",
            requirements: DEFAULT_REQUIREMENTS,
            importSections: DEFAULT_IMPORT,
            view,
        }
        const may = (sections?: PackageSection[], from: PreviewedPackage = previewed) =>
            mayApply(
                from,
                "t1",
                "doc-1",
                DEFAULT_REQUIREMENTS,
                null,
                undefined,
                undefined,
                sections
            )
        expect(may(DEFAULT_IMPORT)).toBe(true)
        expect(may([...PACKAGE_SECTIONS])).toBe(false)
        // A preview that sent no selection is not this one.
        expect(may(DEFAULT_IMPORT, {...previewed, importSections: undefined})).toBe(false)
        expect(sameImport(undefined, undefined)).toBe(true)
        expect(sameImport(undefined, [])).toBe(false)
    })

    it("binds the selection, the Projects choice and the timezone together", () => {
        const view = readApplication(record("previewed"))!
        const previewed: PreviewedPackage = {
            tenantId: "t1",
            documentId: "doc-1",
            requirements: DEFAULT_REQUIREMENTS,
            projects: "import",
            projectsTimezone: "Asia/Manila",
            importSections: DEFAULT_IMPORT,
            view,
        }
        const may = (
            projects: "import" | "skip",
            zone: string | null,
            sections: PackageSection[]
        ) =>
            mayApply(previewed, "t1", "doc-1", DEFAULT_REQUIREMENTS, null, projects, zone, sections)
        expect(may("import", "Asia/Manila", DEFAULT_IMPORT)).toBe(true)
        // Any one of them changed since the Preview refuses the Apply.
        expect(may("skip", "Asia/Manila", DEFAULT_IMPORT)).toBe(false)
        expect(may("import", "UTC", DEFAULT_IMPORT)).toBe(false)
        expect(may("import", "Asia/Manila", [...PACKAGE_SECTIONS])).toBe(false)
        expect(may("import", "Asia/Manila", toggleImport(DEFAULT_IMPORT, "tenant-settings"))).toBe(
            false
        )
    })

    it("reads each recorded Projects result honestly", () => {
        expect(readProjects(undefined)).toBeUndefined()
        expect(readProjects({choice: "maybe"})).toBeUndefined()
        expect(readProjects({choice: "skip", status: {state: "not-selected"}})).toMatchObject({
            choice: "skip",
            state: "not-selected",
            errors: [],
            earlierApplied: false,
        })
        const preview = {
            projectId: "p-1",
            projectExists: true,
            name: "General",
            source: {},
            counts: {create: 1, update: 2, unchanged: 3, delete: 0, kept: 1},
            pluginEnabled: true,
            identical: false,
        }
        expect(
            readProjects({choice: "import", status: {state: "previewed", preview}})
        ).toMatchObject({
            state: "previewed",
            projectId: "p-1",
            projectExists: true,
            counts: {create: 1, update: 2, unchanged: 3, delete: 0, kept: 1},
            enablesPlugin: false,
        })
        expect(
            readProjects({
                choice: "import",
                status: {state: "previewed", preview: {...preview, pluginEnabled: false}},
            })?.enablesPlugin
        ).toBe(true)
        expect(
            readProjects({
                choice: "import",
                status: {
                    state: "applied",
                    result: {projectId: "p-1", enabledPlugin: true, source: {}, counts: {}},
                },
                history: {applied: true, projectId: "p-1"},
            })
        ).toMatchObject({state: "applied", enablesPlugin: true, earlierApplied: true})
        expect(
            readProjects({choice: "import", status: {state: "no-schedule", reason: "none"}})
        ).toMatchObject({state: "no-schedule", reason: "none", enablesPlugin: undefined})
        expect(
            readProjects({choice: "import", status: {state: "unknown", error: "lost"}})?.errors
        ).toEqual(["lost"])
    })

    it("never reads a stopped read-only preview as an import that may have been saved", () => {
        const unknown = (step: string | undefined, inFlight: boolean) =>
            readProjects({
                choice: "import",
                status: {state: "unknown", error: "e", ...(step ? {step} : {})},
                history: {applied: false, inFlight},
            })?.state
        // Recorded at the preview step (a Preview or an Apply's preflight).
        expect(unknown("preview", false)).toBe("not-previewed")
        // An earlier record without the step: its write marker tells.
        expect(unknown(undefined, false)).toBe("not-previewed")
        expect(unknown(undefined, true)).toBe("unknown")
        // A write whose result is not known is always "unknown".
        expect(unknown("write", false)).toBe("unknown")
        expect(unknown("write", true)).toBe("unknown")
    })

    it("reads the project's resolved timezone and where the platform took it from", () => {
        const preview = {
            projectId: "p-1",
            projectExists: false,
            name: "General",
            timezone: "Asia/Manila",
            timezoneSource: "signed-event-primary",
            source: {},
            counts: {create: 35, update: 0, unchanged: 0, delete: 0, kept: 0},
            pluginEnabled: false,
            identical: false,
        }
        expect(
            readProjects({choice: "import", status: {state: "previewed", preview}})
        ).toMatchObject({projectTimezone: "Asia/Manila", timezoneSource: "signed-event-primary"})
        // A signed package naming no timezone at all: the Settings default.
        expect(
            readProjects({
                choice: "import",
                status: {
                    state: "previewed",
                    preview: {...preview, timezoneSource: "settings-default"},
                },
            })
        ).toMatchObject({projectTimezone: "Asia/Manila", timezoneSource: "settings-default"})
        // A source this portal does not know, or an older record: not shown.
        const odd = readProjects({
            choice: "import",
            status: {state: "previewed", preview: {...preview, timezoneSource: "browser"}},
        })
        expect(odd?.timezoneSource).toBeUndefined()
        expect(odd?.projectTimezone).toBe("Asia/Manila")
        const older: Record<string, unknown> = {...preview}
        delete older.timezoneSource
        expect(
            readProjects({choice: "import", status: {state: "previewed", preview: older}})
                ?.timezoneSource
        ).toBeUndefined()
    })

    it("counts a blocked Projects import as a blocker of the run, and nothing else", () => {
        const blocked = record("previewed") as any
        blocked.application.projects = {
            choice: "import",
            status: {state: "blocked", errors: ["unsigned"]},
        }
        expect(readApplication(blocked)!.blockers).toEqual(["projects: unsigned"])
        const none = record("previewed") as any
        none.application.projects = {
            choice: "import",
            status: {state: "no-schedule", reason: "no event"},
        }
        expect(readApplication(none)!.blockers).toEqual([])
        expect(readApplication(record("previewed"))!.projects).toBeUndefined()
        const resumed = record("applied") as any
        resumed.application.resumedFrom = "task-a"
        expect(readApplication(resumed)!.resumedFrom).toBe("task-a")
    })
})

describe("platform text", () => {
    it("redacts token-like runs and bounds its length", () => {
        expect(safeText(`bad secret ${"Ab9".repeat(20)} here`)).toBe("bad secret [redacted] here")
        expect(safeText("x ".repeat(400)).length).toBeLessThanOrEqual(301)
        expect(safeText("import failed")).toBe("import failed")
    })
})

describe("portable messaging preview", () => {
    it("recognizes the messaging section without requiring it for legacy deliveries", () => {
        expect(PACKAGE_SECTIONS).toContain("messaging-accounts")
        expect(COMPLETE_DELIVERY.sections).not.toContain("messaging-accounts")
    })

    it("shows portable account actions and omits unrelated payload fields", () => {
        expect(
            changeLines([
                {
                    reference: "package:ses",
                    action: "create",
                    channel: "EMAIL",
                    provider: "AWS_SES",
                    secret: "not-for-display",
                },
                {reference: "package:sns", action: "reuse", channel: "SMS", provider: "AWS_SNS"},
            ])
        ).toEqual(["package:ses · create · EMAIL · AWS_SES", "package:sns · reuse · SMS · AWS_SNS"])
    })

    it("shows a typed portable replacement and never displays account IDs or keys", () => {
        const change = {
            reference: "package:sns",
            action: "replace",
            channel: "SMS",
            provider: "AWS_SNS",
            accountId: "private-id",
            secret: "not-for-display",
        }
        expect(hasPortableReplacement([change])).toBe(true)
        expect(hasPortableReplacement([{...change, action: "reuse"}])).toBe(false)
        expect(hasPortableReplacement([{...change, reference: "not-a-portable-ref"}])).toBe(false)
        expect(changeLines([change], "Localized replacement")).toEqual([
            "package:sns · Localized replacement · SMS · AWS_SNS",
        ])
    })

    it("distinguishes a linked account from an enabled OTP or notice", () => {
        expect(
            changeLines({
                pendingMessaging: [
                    {channel: "EMAIL", purposes: ["OTP", "NOTICE", "INTERNAL"]},
                    {channel: "SMS", purposes: []},
                ],
            })
        ).toEqual(["EMAIL: OTP, NOTICE disabled pending provider verification"])
    })
})
