// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {IPermissions} from "@/types/keycloak"
import {
    ORIGINAL_REQUIREMENTS,
    ORIGINAL_SHA,
    partialApply,
    record,
    refusedPreview,
} from "./configurationPackage.fixture"
import {
    PACKAGE_SECTIONS,
    readApplication,
    sectionsToChange,
    type ProjectsView,
    type SectionView,
} from "./configurationPackage"
import {
    PROJECTS_ROW,
    projectsBadge,
    projectsRow,
    readRecovery,
    changingItems,
    changingSections,
    headerActions,
    trustBlockedHelp,
    isConfirmedApply,
    lastAppliedReceipt,
    readRunIdentity,
    missingPackagePermissions,
    orderedSectionBadges,
    runStages,
    sectionBadge,
} from "./packageOverview"

const section = (state: string, extra: Partial<SectionView> = {}): SectionView => ({
    section: "trustees",
    members: [],
    state,
    earlierApplied: false,
    submissions: [],
    ...extra,
})

describe("sectionBadge reads only the recorded section state", () => {
    it.each<[string, Partial<SectionView>, boolean, string]>([
        ["applied", {}, false, "applied"],
        ["unchanged", {}, false, "unchanged"],
        [
            "previewed",
            {preview: {needsApply: true, changes: [], blockers: []}},
            false,
            "willChange",
        ],
        [
            "previewed",
            {preview: {needsApply: false, changes: [], blockers: []}},
            false,
            "unchanged",
        ],
        ["blocked", {}, false, "blocked"],
        ["missing", {}, false, "missing"],
        ["not-included", {}, false, "notInPackage"],
        // Carried by the package and intentionally not imported: never "not in package".
        ["skipped", {}, false, "skipped"],
        ["failed", {}, false, "failed"],
        ["unknown", {}, false, "notConfirmed"],
        ["submitting", {}, true, "applying"],
        // A run that ended with a submission still open is not confirmed, never applied.
        ["submitting", {}, false, "notConfirmed"],
        ["pending", {}, true, "waiting"],
        ["pending", {}, false, "notStarted"],
        ["something-new", {}, false, "notConfirmed"],
    ])("%s (running %s) → %s", (state, extra, running, expected) => {
        expect(sectionBadge(section(state, extra), running)).toBe(expected)
    })

    it("says nothing was run for a section absent from the record", () => {
        expect(sectionBadge(undefined, false)).toBe("notRun")
    })
})

it("lists every section once, in the platform's apply order, whatever the record's order", () => {
    const view = readApplication(record("applied"))
    const reversed = view && {...view, sections: [...view.sections].reverse()}
    const badges = orderedSectionBadges(reversed, false, "SUCCESS")
    expect(badges.map((b) => b.section)).toEqual([...PACKAGE_SECTIONS])
    expect(badges.find((b) => b.section === "tenant-configuration")?.badge).toBe("applied")
    expect(badges.find((b) => b.section === "election-event")?.badge).toBe("applied")
    expect(badges.find((b) => b.section === "trustees")?.badge).toBe("notRun")
})

it("folds a refused preview's blocked and missing rows into the ordered sections", () => {
    const view = readApplication(refusedPreview(["unknown role x"], {missingTrustees: true}))
    const badges = orderedSectionBadges(view, false, "FAILED")
    expect(badges.find((b) => b.section === "tenant-configuration")?.badge).toBe("blocked")
    expect(badges.find((b) => b.section === "trustees")?.badge).toBe("missing")
})

describe("the Projects row reads only the record's Projects status", () => {
    const projects = (state: string, extra: Partial<ProjectsView> = {}): ProjectsView => ({
        choice: "import",
        state,
        errors: [],
        earlierApplied: false,
        ...extra,
    })
    const counts = (create: number) => ({create, update: 0, unchanged: 3, delete: 0, kept: 0})

    it.each<[string, Partial<ProjectsView>, boolean, string]>([
        // Deselected: nothing in Projects was read or changed.
        ["not-selected", {choice: "skip"}, false, "skipped"],
        // Optional and absent from the package: reported, never a blocker.
        ["no-schedule", {}, false, "notInPackage"],
        ["previewed", {counts: counts(35)}, false, "willChange"],
        ["previewed", {counts: counts(0)}, false, "unchanged"],
        ["previewed", {counts: counts(0), enablesPlugin: true}, false, "willChange"],
        ["unchanged", {}, false, "unchanged"],
        ["applied", {}, false, "applied"],
        ["failed", {}, false, "failed"],
        ["blocked", {}, false, "blocked"],
        ["needs-timezone", {}, false, "blocked"],
        ["pending", {}, true, "waiting"],
        // Never reached: the sections before it say what was applied.
        ["pending", {}, false, "notStarted"],
        ["unknown", {}, false, "notConfirmed"],
        // The preview stopped: nothing was written, so never "not confirmed".
        ["not-previewed", {}, false, "failed"],
        ["applied", {inFlight: true}, false, "notConfirmed"],
        ["pending", {inFlight: true}, true, "applying"],
        ["something-new", {}, false, "notConfirmed"],
    ])("%s %j (running %s) → %s", (state, extra, running, expected) => {
        expect(projectsBadge(projects(state, extra), running)).toBe(expected)
    })

    it("says nothing was run for a record without Projects", () => {
        expect(projectsBadge(undefined, false)).toBe("notRun")
        expect(projectsRow(null, false, undefined)).toEqual({badge: "notRun"})
    })

    it("never shows Projects applied when the task row does not confirm the run", () => {
        const view = readApplication(record("applied"))!
        const withProjects = {...view, projects: projects("applied")}
        expect(projectsRow(withProjects, false, "SUCCESS").badge).toBe("applied")
        expect(projectsRow(withProjects, false, "FAILED").badge).toBe("notConfirmed")
        expect(projectsRow(withProjects, false, "SUCCESS").view).toBe(withProjects.projects)
    })

    it("reports an unconfirmed Projects result as not known, wherever it is shown", () => {
        const view = readApplication(record("applied"))!
        const withProjects = {...view, projects: projects("applied", {earlierApplied: true})}
        const row = projectsRow(withProjects, false, "FAILED")
        // The ProjectsResult reads this state: the same one the badge and history use.
        expect(row.view?.state).toBe("unknown")
        // What earlier runs applied is still reported, never rolled back.
        expect(row.view?.earlierApplied).toBe(true)
        expect(withProjects.projects.state).toBe("applied")
        const unsettled = {...view, projects: projects("pending", {inFlight: true})}
        expect(projectsRow(unsettled, false, "FAILED").view?.state).toBe("unknown")
        // While its run is still writing it is not called unknown yet.
        expect(projectsRow(unsettled, true, "IN_PROGRESS").view?.state).toBe("pending")
        // A stopped preview wrote nothing: it is never shown as "not known
        // whether it was imported", in a Preview or an Apply's preflight.
        const stoppedPreview = {...view, projects: projects("not-previewed")}
        expect(projectsRow(stoppedPreview, false, "FAILED")).toMatchObject({
            badge: "failed",
            view: {state: "not-previewed"},
        })
    })

    it("is a presentation row only: never a package section", () => {
        expect(PACKAGE_SECTIONS as readonly string[]).not.toContain(PROJECTS_ROW)
    })
})

describe("runStages: Package → Preview → Review → Apply", () => {
    const states = (phase: Parameters<typeof runStages>[0], mode?: "preview" | "apply") =>
        runStages(phase, mode).map((stage) => `${stage.step}:${stage.state}`)

    it("has no stage done before a package is chosen", () => {
        expect(states("choose")).toEqual([
            "package:current",
            "preview:pending",
            "review:pending",
            "apply:pending",
        ])
    })
    it("marks a blocked preview as blocked, never reviewable", () => {
        expect(states("previewBlocked", "preview")).toEqual([
            "package:done",
            "preview:blocked",
            "review:pending",
            "apply:pending",
        ])
    })
    it("marks an out-of-date preview as stale", () => {
        expect(states("previewAgain", "preview")[1]).toBe("preview:stale")
    })
    it("puts Review as current once a preview may be applied", () => {
        expect(states("review", "preview")).toEqual([
            "package:done",
            "preview:done",
            "review:current",
            "apply:pending",
        ])
    })
    it("reports a genuine failure on the step that failed", () => {
        expect(states("attention", "apply")[3]).toBe("apply:attention")
        expect(states("attention", "preview")[1]).toBe("preview:attention")
    })
    it("claims Apply done only on a completed apply", () => {
        expect(states("complete", "apply")).toEqual([
            "package:done",
            "preview:done",
            "review:done",
            "apply:done",
        ])
    })
})

describe("headerActions", () => {
    it("offers Review and apply when the preview may be applied", () => {
        expect(headerActions("review")).toEqual({primary: "reviewAndApply", secondary: "upload"})
    })
    it("never offers Apply for a blocked preview", () => {
        const actions = headerActions("previewBlocked")
        expect(actions).toEqual({primary: "importFixed", secondary: "changeRequirements"})
        expect(Object.values(actions)).not.toContain("reviewAndApply")
    })
    it("offers Preview again for an out-of-date preview, never Apply", () => {
        expect(headerActions("previewAgain")).toEqual({
            primary: "previewAgain",
            secondary: "upload",
        })
    })
    it("routes a missing signer roster to Signing trust, keeping import disabled", () => {
        expect(headerActions("trustBlocked", "missingRoster")).toEqual({
            primary: "openTrust",
            secondary: "upload",
        })
    })
    it("offers Check again when the trust check failed", () => {
        expect(headerActions("trustBlocked", "checkFailed")).toEqual({
            primary: "upload",
            secondary: "checkAgain",
        })
        expect(headerActions("trustBlocked")).toEqual(headerActions("trustBlocked", "checkFailed"))
    })
    it.each([
        "choose",
        "complete",
        "attention",
        "waitingForTrust",
        "starting",
        "previewing",
        "applying",
    ] as const)("%s keeps Import package as the primary action", (phase) => {
        expect(headerActions(phase).primary).toBe("upload")
    })
})

describe("lastAppliedReceipt: what is applied on this tenant", () => {
    const row = (
        id: string,
        annotations: unknown,
        execution_status = "SUCCESS",
        created_at = `2026-11-2${id.length}T10:00:00Z`
    ) => ({id, created_at, execution_status, executed_by_user: "ops.lead", annotations})

    it("is the newest successfully applied run, skipping later previews and failures", () => {
        const rows = [
            row("preview-later", record("previewed")),
            row("failed-apply", record("failed"), "FAILED"),
            row("applied-1", record("applied")),
            row("applied-0", record("applied")),
        ]
        expect(lastAppliedReceipt(rows)).toEqual({
            taskId: "applied-1",
            startedAt: rows[2].created_at,
            appliedBy: "ops.lead",
            packageSha256: "abcdef0123456789abcdef",
        })
    })
    it("is unknown, not empty, while the history has not answered", () => {
        expect(lastAppliedReceipt(undefined)).toBeUndefined()
    })
    it("is null when the recent history holds no applied run", () => {
        expect(lastAppliedReceipt([row("p", record("previewed"))])).toBeNull()
    })
    it("never treats a bare SUCCESS without an applied record as applied", () => {
        expect(lastAppliedReceipt([row("bare", {}, "SUCCESS")])).toBeNull()
    })
})

it("names exactly the grants the operator lacks on the tenant", () => {
    const held = new Set<IPermissions>([IPermissions.TENANT_WRITE, IPermissions.USER_WRITE])
    const isAuthorized = (_: boolean, tenant: string | null, permission: IPermissions) =>
        tenant === "t1" && held.has(permission)
    expect(missingPackagePermissions("t1", isAuthorized)).toEqual([
        "role-write",
        "trustee-create",
        "trustee-write",
        "election-event-create",
    ])
    expect(missingPackagePermissions(null, isAuthorized)).toEqual([])
})

describe("readRunIdentity: only what the platform persisted on the run", () => {
    it("reads the bound requirements and signer roster generation", () => {
        const annotations = record("previewed")
        Object.assign(annotations.application, {
            managedRequirements: {
                sections: ["trustees", "tenant-configuration"],
                census: "required",
            },
            managedRosterBinding: {sha256: "ab".repeat(32), generation: 3, requiredApprovals: 2},
        })
        expect(readRunIdentity(annotations)).toEqual({
            packageSha256: "abcdef0123456789abcdef",
            requirements: {sections: ["tenant-configuration", "trustees"], census: "required"},
            roster: {sha256: "ab".repeat(32), generation: 3, requiredApprovals: 2},
        })
    })
    it("omits what a run did not record instead of guessing", () => {
        expect(readRunIdentity(record("applied"))).toEqual({
            packageSha256: "abcdef0123456789abcdef",
        })
        expect(readRunIdentity({})).toBeNull()
    })
    it("ignores malformed bindings and unknown sections", () => {
        const annotations = record("previewed")
        Object.assign(annotations.application, {
            managedRequirements: {sections: ["tenant-configuration", "bogus"], census: "required"},
            managedRosterBinding: {sha256: "not-a-digest", generation: 3, requiredApprovals: 2},
        })
        expect(readRunIdentity(annotations)).toEqual({packageSha256: "abcdef0123456789abcdef"})
    })
})

it("lists the sections a preview would change, in apply order", () => {
    const view = readApplication(record("previewed"))
    const reversed = view && {...view, sections: [...view.sections].reverse()}
    expect(changingSections(reversed)).toEqual(["tenant-configuration"])
    expect(changingSections(null)).toEqual([])
})

describe("a preview that changes only Projects", () => {
    const projectsOnly = (counts: number, enablesPlugin = false) => {
        const view = readApplication(record("previewed"))!
        return {
            ...view,
            sections: view.sections.map((s) => ({...s, preview: undefined, state: "unchanged"})),
            projects: {
                choice: "import" as const,
                state: "previewed",
                counts: {create: counts, update: 0, unchanged: 0, delete: 0, kept: 0},
                enablesPlugin,
                errors: [],
                earlierApplied: false,
            },
        }
    }

    it("lists Projects after the sections, in apply order, and counts it", () => {
        const view = projectsOnly(3)
        expect(changingSections(view)).toEqual([])
        expect(changingItems(view)).toEqual([PROJECTS_ROW])
        expect(changingItems(projectsOnly(0, true))).toEqual([PROJECTS_ROW])
        const both = {...view, sections: readApplication(record("previewed"))!.sections}
        expect(changingItems(both)).toEqual(["tenant-configuration", PROJECTS_ROW])
    })

    it("does not count Projects that change nothing or are not imported", () => {
        expect(changingItems(projectsOnly(0))).toEqual([])
        const skipped = projectsOnly(3)
        skipped.projects = {...skipped.projects, choice: "skip" as never}
        expect(changingItems(skipped)).toEqual([])
        expect(changingItems(null)).toEqual([])
    })
})

it("lists and counts messaging account changes the confirmation shows, even without needsApply", () => {
    const annotations = record("previewed")
    annotations.application.sections.push({
        section: "messaging-accounts",
        members: ["tenant_messaging_accounts.json"],
        status: {
            state: "previewed",
            preview: {
                needsApply: false,
                blockers: [],
                changes: [{reference: "package:ses", action: "replace", channel: "EMAIL"}],
            },
        },
        history: {submissions: [], inFlight: null, applied: false},
    } as never)
    const view = readApplication(annotations)!
    expect(changingSections(view)).toEqual(["tenant-configuration", "messaging-accounts"])
    expect(sectionsToChange(view)).toBe(changingSections(view).length)
})

it("does not list a messaging section whose preview proposes no account change", () => {
    const annotations = record("previewed")
    annotations.application.sections.push({
        section: "messaging-accounts",
        members: [],
        status: {state: "previewed", preview: {needsApply: false, blockers: [], changes: []}},
        history: {submissions: [], inFlight: null, applied: false},
    } as never)
    const view = readApplication(annotations)!
    expect(changingSections(view)).toEqual(["tenant-configuration"])
    expect(sectionsToChange(view)).toBe(1)
})

describe("applied is claimed only when the record and the task row agree", () => {
    const applied = () => readApplication(record("applied"))
    it.each([
        ["SUCCESS", true],
        ["FAILED", false],
        ["CANCELLED", false],
        ["IN_PROGRESS", false],
        [undefined, false],
    ])("task %s → confirmed %s", (status, confirmed) => {
        expect(isConfirmedApply(applied(), status)).toBe(confirmed)
        const badge = orderedSectionBadges(applied(), false, status).find(
            (row) => row.section === "tenant-configuration"
        )?.badge
        expect(badge).toBe(confirmed ? "applied" : "notConfirmed")
    })
    it("keeps a partially failed run's genuinely applied sections", () => {
        const failed = readApplication(record("failed"))
        const rows = orderedSectionBadges(failed, false, "FAILED")
        expect(rows.find((row) => row.section === "tenant-configuration")?.badge).toBe("applied")
        expect(rows.find((row) => row.section === "election-event")?.badge).toBe("failed")
    })
    it("never counts a preview as an application", () => {
        expect(isConfirmedApply(readApplication(record("previewed")), "SUCCESS")).toBe(false)
    })
})

it("badges a previewed Messaging account change as Will change, as the confirmation lists it", () => {
    expect(
        sectionBadge(
            {
                section: "messaging-accounts",
                members: [],
                state: "previewed",
                preview: {
                    needsApply: false,
                    blockers: [],
                    changes: [{reference: "package:ses", action: "replace"}],
                },
                earlierApplied: false,
                submissions: [],
            },
            false
        )
    ).toBe("willChange")
})

describe("readRecovery: continuing the same signed import", () => {
    const row = (annotations: unknown, id = "task-a", execution_status = "FAILED") => ({
        id,
        created_at: "2026-11-26T09:44:00Z",
        execution_status,
        executed_by_user: "ops.lead",
        annotations,
    })
    const legacy = {managed: false, binding: null}
    const local = {
        taskId: "task-a",
        mode: "apply" as const,
        documentId: "doc-1",
        requirements: ORIGINAL_REQUIREMENTS as never,
        expectedSha: null,
    }

    it("continues the latest stopped Apply with its own identity, keeping applied sections", () => {
        expect(readRecovery([row(partialApply())], "t1", legacy, null)).toEqual({
            kind: "recoverable",
            taskId: "task-a",
            packageSha256: ORIGINAL_SHA,
            requirements: ORIGINAL_REQUIREMENTS,
            applied: [
                "tenant-configuration",
                "tenant-settings",
                "role-permissions",
                "admin-accounts",
                "messaging-accounts",
            ],
            remaining: ["election-event"],
            // No document is assumed retained: the same file is chosen again.
            documentId: null,
        })
    })

    it("continues with the run's own selection and never counts a skipped section as left", () => {
        const {application} = partialApply()
        const sections = application.sections.map((section) =>
            section.section === "trustees" ? {...section, status: {state: "skipped"}} : section
        )
        const selection = [
            "tenant-configuration",
            "tenant-settings",
            "role-permissions",
            "admin-accounts",
            "messaging-accounts",
            "election-event",
            "census",
        ]
        expect(
            readRecovery(
                [row({application: {...application, sections, selection}})],
                "t1",
                legacy,
                null
            )
        ).toMatchObject({
            kind: "recoverable",
            remaining: ["election-event"],
            importSections: selection.filter((name) => name !== "census"),
        })
        // A selection this portal cannot read is never widened to everything.
        expect(
            readRecovery(
                [row({application: {...application, sections, selection: ["trustee"]}})],
                "t1",
                legacy,
                null
            )
        ).toMatchObject({kind: "blocked", reason: "requirementsUnknown"})
    })

    it("includes the latest failed section even if an earlier run applied it", () => {
        const {application} = partialApply()
        const sections = application.sections.map((section) =>
            section.section === "election-event"
                ? {...section, history: {...section.history, applied: true}}
                : section
        )
        expect(
            readRecovery([row({application: {...application, sections}})], "t1", legacy, null)
        ).toMatchObject({kind: "recoverable", remaining: ["election-event"]})
    })

    it("does not report reused messaging accounts as a write", () => {
        const {application} = partialApply()
        const sections = application.sections.map((section) => {
            if (section.section === "election-event") return section
            if (section.section === "messaging-accounts") {
                const submission = {taskId: "task-s6", detail: {changes: [{action: "reuse"}]}}
                return {
                    ...section,
                    status: {state: "applied", submission},
                    history: {...section.history, submissions: [submission]},
                }
            }
            return {
                ...section,
                status: {state: "unchanged"},
                history: {submissions: [], applied: false},
            }
        })
        expect(
            readRecovery([row({application: {...application, sections}})], "t1", legacy, null)
        ).toMatchObject({kind: "recoverable", applied: [], remaining: ["election-event"]})
    })

    it("reuses the same uploaded document only from the browser that followed that run", () => {
        const plain = readRecovery([row(partialApply())], "t1", legacy, local)
        expect(plain.kind === "recoverable" && plain.documentId).toBe("doc-1")
        // Encrypted bytes are never assumed retained: choose the same file again.
        const encrypted = readRecovery([row(partialApply())], "t1", legacy, {
            ...local,
            encryptedPayloadSha256: ORIGINAL_SHA,
        })
        expect(encrypted.kind === "recoverable" && encrypted.documentId).toBeNull()
        const otherRun = readRecovery([row(partialApply())], "t1", legacy, {
            ...local,
            taskId: "task-other",
        })
        expect(otherRun.kind === "recoverable" && otherRun.documentId).toBeNull()
    })

    it("takes legacy requirements only from the browser that followed the run", () => {
        const unrecorded = row(partialApply({requirements: null}))
        expect(readRecovery([unrecorded], "t1", legacy, null)).toMatchObject({
            kind: "blocked",
            taskId: "task-a",
            reason: "requirementsUnknown",
        })
        const followed = readRecovery([unrecorded], "t1", legacy, local)
        expect(followed.kind === "recoverable" && followed.requirements).toEqual(
            ORIGINAL_REQUIREMENTS
        )
    })

    it("waits while a submission is unsettled", () => {
        expect(
            readRecovery([row(partialApply({inFlight: "task-s7"}))], "t1", legacy, null)
        ).toMatchObject({kind: "blocked", reason: "unsettled"})
        expect(
            readRecovery([row(partialApply({outcome: "unknown"}))], "t1", legacy, null)
        ).toMatchObject({kind: "blocked", reason: "unsettled"})
    })

    it("fails closed when the signer roster is not the one the run began under", () => {
        const binding = {sha256: "ab".repeat(32), generation: 3, requiredApprovals: 2}
        const bound = row(partialApply({rosterBinding: binding}))
        expect(readRecovery([bound], "t1", {managed: true, binding: {...binding}}, null).kind).toBe(
            "recoverable"
        )
        for (const current of [
            {managed: true, binding: {...binding, generation: 4}},
            {managed: true, binding: {...binding, sha256: "cd".repeat(32)}},
            {managed: true, binding: {...binding, requiredApprovals: 3}},
            legacy,
        ]) {
            expect(readRecovery([bound], "t1", current, null)).toMatchObject({
                kind: "blocked",
                reason: "rosterChanged",
            })
        }
        expect(
            readRecovery([row(partialApply())], "t1", {managed: true, binding}, null)
        ).toMatchObject({kind: "blocked", reason: "rosterChanged"})
    })

    it.each([
        [
            "a newer unclassified task is unsettled",
            [row({}, "task-next", "IN_PROGRESS"), row(partialApply())],
        ],
        ["the latest Apply succeeded", [row(partialApply(), "task-a", "SUCCESS")]],
        ["the task is still running", [row(partialApply(), "task-a", "IN_PROGRESS")]],
        ["it is another tenant's record", [row(partialApply({tenantId: "t2"}))]],
        ["its digest is malformed", [row(partialApply({sha: "abc"}))]],
        ["it is a refused Preview", [row(refusedPreview(["x"]))]],
        [
            "it is an Apply refused before any section",
            [row({application: {...partialApply().application, outcome: "refused"}})],
        ],
        ["it is a generic failure without a record", [row({})]],
    ])("offers nothing when %s", (_, rows) => {
        expect(readRecovery(rows, "t1", legacy, null)).toEqual({kind: "none"})
    })

    it("retains the failed apply when a new preview becomes latest", () => {
        expect(
            readRecovery(
                [row(record("previewed"), "task-p", "SUCCESS"), row(partialApply())],
                "t1",
                legacy,
                null
            )
        ).toMatchObject({kind: "recoverable", taskId: "task-a"})
    })

    it("accepts a started failure with recorded submissions but no applied section", () => {
        const {application} = partialApply()
        const started = {
            application: {
                ...application,
                sections: application.sections.map((section) => ({
                    ...section,
                    status:
                        section.section === "election-event"
                            ? section.status
                            : {state: "not-included"},
                    history:
                        section.section === "election-event"
                            ? section.history
                            : {
                                  submissions: [],
                                  inFlight: null,
                                  applied: false,
                              },
                })),
            },
        }
        expect(readRecovery([row(started)], "t1", legacy, null)).toMatchObject({
            kind: "recoverable",
            applied: [],
            remaining: ["election-event"],
        })
    })

    it("retains the unfinished Apply after a later recordless failed task", () => {
        expect(
            readRecovery([row({}, "task-later", "FAILED"), row(partialApply())], "t1", legacy, null)
        ).toMatchObject({kind: "recoverable", taskId: "task-a"})
        expect(
            readRecovery(
                [row({application: {}}, "task-malformed", "FAILED"), row(partialApply())],
                "t1",
                legacy,
                null
            )
        ).toEqual({kind: "none"})
    })

    it("offers nothing for a failed Apply that applied nothing yet", () => {
        const {application} = partialApply()
        const untouched = {
            application: {
                ...application,
                sections: application.sections.map((section) => ({
                    ...section,
                    status: {state: "pending"},
                    history: {submissions: [], inFlight: null, applied: false},
                })),
            },
        }
        expect(readRecovery([row(untouched)], "t1", legacy, null)).toEqual({kind: "none"})
    })

    it("is unknown until the history has answered", () => {
        expect(readRecovery(undefined, "t1", legacy, null)).toEqual({kind: "none"})
    })
})

describe("trustBlockedHelp", () => {
    it("says who activates a missing roster, as after a tenant reset", () => {
        expect(trustBlockedHelp("missingRoster", "0", true)).toBe("helpNoRoster")
        expect(trustBlockedHelp("missingRoster", "0", false)).toBe("helpNoRosterLocked")
    })
    it("keeps the general help for a roster to replace or a failed check", () => {
        expect(trustBlockedHelp("missingRoster", "3", true)).toBe("help")
        expect(trustBlockedHelp("checkFailed", "0", true)).toBe("help")
        expect(trustBlockedHelp("checkFailed", undefined, false)).toBe("help")
    })
})
