/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {ThemeProvider} from "@mui/material/styles"
import {adminTheme} from "../../../../ui-essentials/src/services/theme"
import {
    ORIGINAL_REQUIREMENTS,
    ORIGINAL_SHA,
    partialApply,
    record,
    refusedPreview,
    remainingPreview,
} from "./configurationPackage.fixture"
import {
    DEFAULT_IMPORT,
    DEFAULT_REQUIREMENTS,
    PACKAGE_SECTIONS,
    importSectionNames,
} from "./configurationPackage"

/** What the import checklist sends by default: all but Trustees, census with the event. */
const DEFAULT_IMPORT_NAMES = importSectionNames(DEFAULT_IMPORT)
/** A continuation of a run that recorded no selection imports everything, explicitly. */
const ALL_IMPORT_NAMES = importSectionNames([...PACKAGE_SECTIONS])
import {
    notifyConfigurationPackageElectionImported,
    useConfigurationPackageElectionRefresh,
} from "@/hooks/useConfigurationPackageElectionRefresh"
import type {RosterStatus} from "./ArchitectSignerRoster"
import {usePendingConfigurationPackageRefresh} from "@/hooks/usePendingConfigurationPackageRefresh"

// LinkBehavior is not exercised by these controls.
jest.mock("react-router-dom", () => ({Link: "a"}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        disabledButtonStyle: jest.requireActual("../../../../ui-essentials/src/services/theme")
            .disabledButtonStyle,
    }),
    {virtual: true}
)

const mockApply = jest.fn()
const mockManagedApply = jest.fn()
const rosterSha = "a1".repeat(32)
const legacyRoster: RosterStatus = {
    mode: "not_enabled",
    generation: "0",
    active_sha256: null,
    required_approvals: 2,
    can_manage: false,
}
const managedRoster: RosterStatus = {
    ...legacyRoster,
    mode: "portal_managed",
    generation: "1",
    active_sha256: rosterSha,
}
let mockRoster: RosterStatus | null = legacyRoster
const mockRosterRead = jest.fn(async (): Promise<RosterStatus | null> => mockRoster)
jest.mock("./ArchitectSignerRoster", () => ({
    ArchitectSignerRoster: () => null,
    rosterStateAllowsImport: (status: RosterStatus | null) =>
        status?.mode === "not_enabled" || !!status?.active_sha256,
    useArchitectSignerRoster: () => ({
        status: mockRoster,
        loading: false,
        read: mockRosterRead,
    }),
}))
const mockTaskQuery = jest.fn()
const mockMenuPoll = jest.fn(async (_options: unknown) => ({
    data: {sequent_backend_tasks_execution: mockTask ? [mockTask] : []},
}))
const mockApollo = {query: mockMenuPoll}
let mockTask: any = null
let mockAllowed: boolean | ((permission: string) => boolean) = true
let mockHistory: unknown[] = []
let mockActor = "operator-a"
let mockTenant = "t1"
let mockTaskError: unknown = undefined
let mockSha = ""
let mockEncryptedSha: string | undefined
const mockStopPolling = jest.fn()
const mockRefetch = jest.fn(() => Promise.resolve())
const mockHistoryOptions = jest.fn()

// The trust section has its own tests (ConfigurationSigningSettings.test.tsx);
// here it only has to be on the page.
jest.mock("./ArchitectApprovalPolicy", () => ({
    ArchitectApprovalPolicy: () => null,
}))
jest.mock("./ConfigurationSigningSettings", () => ({
    ConfigurationSigningSettings: ({tenantId}: {tenantId: string}) => (
        <div data-testid="configuration-signing">{tenantId}</div>
    ),
}))
jest.mock("@/queries/ApplyConfigurationPackage", () => ({
    APPLY_CONFIGURATION_PACKAGE: "APPLY",
    APPLY_MANAGED_CONFIGURATION_PACKAGE: "MANAGED",
    LIST_PACKAGE_APPLICATIONS: "HISTORY",
    GET_PACKAGE_TASK: "TASK",
}))
// The refresh hook's own elections tree query; its tests cover it with Apollo.
jest.mock("@/queries/GetElectionEventsTree", () => ({FETCH_ELECTIONS_TREE: "ELECTIONS_TREE"}))
jest.mock("@apollo/client", () => ({
    useApolloClient: () => mockApollo,
    useMutation: (op: string) => [op === "MANAGED" ? mockManagedApply : mockApply],
    useQuery: (query: string, options: any) => {
        if (query === "TASK") {
            mockTaskQuery(options)
            return {
                data:
                    options.skip || !mockTask
                        ? undefined
                        : {
                              sequent_backend_tasks_execution:
                                  mockTask === "none" ? [] : [mockTask],
                          },
                error: options.skip ? undefined : mockTaskError,
                loading: false,
                startPolling: jest.fn(),
                stopPolling: mockStopPolling,
            }
        }
        mockHistoryOptions(options)
        return {
            data: {sequent_backend_tasks_execution: mockHistory},
            refetch: mockRefetch,
        }
    },
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options ? `${key} ${JSON.stringify(options)}` : key,
    }),
}))
jest.mock("@/providers/TenantContextProvider", () => ({
    useTenantStore: () => [mockTenant],
}))
// The reset card has tests of its own (TenantResetCard.test.tsx).
jest.mock("./TenantResetCard", () => ({TenantResetCard: () => null}))
const mockUpdateToken = jest.fn()
const mockPluginRefresh = jest.fn(async () => undefined)
jest.mock("@/providers/AuthContextProvider", () => {
    const React = require("react")
    return {
        AuthContext: React.createContext({
            isAuthorized: (_superAdmin: boolean, _tenant: string | null, permission: string) =>
                typeof mockAllowed === "function" ? mockAllowed(permission) : mockAllowed,
            get userId() {
                return mockActor
            },
            updateTokenAndPermissionLabels: () => mockUpdateToken(),
        }),
    }
})
jest.mock("@/plugins/PluginProvider", () => ({
    usePlugins: () => ({refresh: mockPluginRefresh}),
}))
// The real drawer and screen are exercised in SettingsConfigurationPackage.upload.test.tsx.
jest.mock("@/components/election-event/import-data/ImportScreen", () => ({
    ImportScreen: ({doImport, doCancel}: any) => (
        <>
            <button
                onClick={() => doImport("doc-1", mockSha, undefined, mockEncryptedSha)}
                data-testid="drawer-upload"
            >
                upload
            </button>
            <button onClick={doCancel} data-testid="drawer-cancel">
                Cancel
            </button>
        </>
    ),
}))
jest.mock("@/components/ElectionHeader", () => () => null)

import {SettingsConfigurationPackage} from "./SettingsConfigurationPackage"

const task = (id: string, status: string, annotations: unknown) => ({
    id,
    execution_status: status,
    annotations,
})
const accepted = (id: string) => ({
    data: {apply_configuration_package: {task_execution: {id}}},
})
const applyButton = () => screen.getByTestId("package-apply") as HTMLButtonElement

const showAdvanced = () => {
    const details = screen.getByTestId("package-advanced-details") as HTMLDetailsElement
    const summary = details.querySelector("summary")
    if (!summary) throw new Error("Advanced options has no disclosure")
    if (!details.open) fireEvent.click(summary)
    expect(details.open).toBe(true)
    return {details, summary}
}

beforeEach(() => {
    jest.clearAllMocks()
    sessionStorage.clear()
    mockTask = null
    mockAllowed = true
    mockHistory = []
    mockActor = "operator-a"
    mockTenant = "t1"
    mockTaskError = undefined
    mockSha = ""
    mockEncryptedSha = undefined
    mockRoster = legacyRoster
    mockRosterRead.mockImplementation(async () => mockRoster)
})

/** Click Apply and confirm it: the application is never one click. */
const apply = async () => {
    fireEvent.click(applyButton())
    await act(async () => {
        fireEvent.click(screen.getByTestId("package-apply-confirm"))
    })
}

const upload = async () => {
    fireEvent.click(screen.getByTestId("package-upload"))
    await act(async () => {
        fireEvent.click(screen.getByTestId("drawer-upload"))
    })
}

/** Render, upload and finish a clean preview, ready to apply. */
const previewed = async () => {
    mockApply.mockResolvedValueOnce(accepted("task-p"))
    const view = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("task-p", "SUCCESS", record("previewed"))
    view.rerender(<SettingsConfigurationPackage />)
    return view
}

it("is not offered without every permission", () => {
    mockAllowed = false
    render(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-not-permitted")).toBeTruthy()
    expect(screen.queryByTestId("package-upload")).toBeNull()
    expect(screen.queryByTestId("package-advanced")).toBeNull()
    expect(screen.queryByTestId("configuration-signing")).toBeNull()
})

it("offers one initial next action and summarizes the closed advanced options without submitting", () => {
    render(<SettingsConfigurationPackage />)
    const workflow = screen.getByTestId("package-workflow")
    expect(
        within(workflow).getByRole("heading", {
            name: "configurationPackage.workflow.phases.choose.title",
        })
    ).toBeTruthy()
    expect(
        screen.getByTestId("package-run-stages").querySelector('[aria-current="step"]')?.textContent
    ).toContain("configurationPackage.hub.stages.package")
    expect(screen.queryByRole("button", {name: "configurationPackage.apply"})).toBeNull()
    expect(
        screen.getByTestId("package-advanced-details").querySelector("summary")?.textContent
    ).toContain("configurationPackage.workflow.censusRequired")
    expect(applyButton().disabled).toBe(true)
    expect(mockApply).not.toHaveBeenCalled()
})

it("never signals Review after changing an already-previewed requirement", async () => {
    await previewed()
    const workflow = screen.getByTestId("package-workflow")
    expect(
        within(workflow).getByRole("heading", {
            name: "configurationPackage.workflow.phases.review.title",
        })
    ).toBeTruthy()
    showAdvanced()
    fireEvent.click(screen.getByRole("checkbox", {name: "census"}))
    expect(
        within(workflow).getByRole("heading", {
            name: "configurationPackage.workflow.phases.previewAgain.title",
        })
    ).toBeTruthy()
    expect(applyButton().disabled).toBe(true)
    expect(mockApply.mock.calls.map(([options]) => options.variables.mode)).toEqual(["preview"])
})

it("discloses advanced controls on demand without changing requirements, including legacy setup", () => {
    render(<SettingsConfigurationPackage />)
    const upload = screen.getByTestId("package-upload")
    const advanced = screen.getByRole("region", {
        name: "configurationPackage.advanced",
    })
    expect(upload.compareDocumentPosition(advanced) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect((screen.getByTestId("package-advanced-details") as HTMLDetailsElement).open).toBe(false)
    const {summary} = showAdvanced()
    expect(screen.getByRole("checkbox", {name: "census"})).toBeTruthy()
    expect(screen.queryByTestId("configuration-signing")).toBeNull()
    fireEvent.click(screen.getByRole("checkbox", {name: "census"}))
    fireEvent.click(summary)
    expect(
        within(advanced).getByText(/configurationPackage\.workflow\.censusOptional/)
    ).toBeTruthy()
    showAdvanced()
    expect((screen.getByRole("checkbox", {name: "census"}) as HTMLInputElement).checked).toBe(false)
    const setup = screen.getByRole("button", {
        name: "configurationPackage.legacySetup",
    })
    expect(setup.getAttribute("aria-expanded")).toBe("false")
    fireEvent.click(setup)
    expect(setup.getAttribute("aria-expanded")).toBe("true")
    const editor = screen.getByTestId("configuration-signing")
    expect(editor.textContent).toBe("t1")
    expect(
        document.getElementById(setup.getAttribute("aria-controls") ?? "")?.contains(editor)
    ).toBe(true)
    expect(mockApply).not.toHaveBeenCalled()
})

it("shows the recorded FAILED/refused preview blocker without allowing Apply", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-tenant").textContent).toContain("t1")
    await upload()
    expect(mockApply).toHaveBeenCalledTimes(1)
    expect(mockApply.mock.calls[0][0].variables).toEqual({
        tenantId: "t1",
        documentId: "doc-1",
        mode: "preview",
        requirements: {
            sections: [
                "tenant-configuration",
                "tenant-settings",
                "role-permissions",
                "admin-accounts",
                "election-event",
            ],
            census: "required",
        },
        projects: "import",
        importSections: DEFAULT_IMPORT_NAMES,
    })
    expect(applyButton().disabled).toBe(true)

    mockTask = task("task-p", "FAILED", refusedPreview(["unknown role x"]))
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-task").textContent).toContain("task-p")
    expect(screen.getByTestId("package-members").textContent).toContain("export_voters-e1.csv")
    expect(
        within(screen.getByTestId("package-workflow")).getByRole("heading", {
            name: "configurationPackage.workflow.phases.previewBlocked.title",
        })
    ).toBeTruthy()
    expect(screen.getByTestId("package-blocked").textContent).toContain("unknown role x")
    fireEvent.click(applyButton())
    expect(screen.queryByTestId("package-apply-confirm")).toBeNull()
    expect(mockApply.mock.calls.map(([options]) => options.variables.mode)).toEqual(["preview"])
    expect(mockManagedApply).not.toHaveBeenCalled()
    expect(screen.getByTestId("section-tenant-configuration").textContent).toContain(
        "unknown role x"
    )
    expect(applyButton().disabled).toBe(true)
    expect(mockStopPolling).toHaveBeenCalled()
})

it("names missing required sections and census even without a recorded blocker string", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task(
        "task-p",
        "FAILED",
        refusedPreview([], {missingTrustees: true, missingCensus: true})
    )
    rerender(<SettingsConfigurationPackage />)
    const alert = screen.getByTestId("package-blocked")
    expect(alert.textContent).toContain("configurationPackage.workflow.missingSection")
    expect(alert.textContent).toContain("configurationPackage.sections.trustees")
    expect(alert.textContent).toContain("configurationPackage.workflow.missingCensus")
    expect(screen.getByTestId("section-trustees").textContent).toContain("missing")
    expect(applyButton().disabled).toBe(true)
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("names the recorded Projects reason when Projects alone refused the preview", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    const {application} = refusedPreview([])
    mockTask = task("task-p", "FAILED", {
        application: {
            ...application,
            projects: {
                choice: "import",
                status: {state: "needs-timezone", errors: ["Choose the project's timezone"]},
            },
        },
    })
    rerender(<SettingsConfigurationPackage />)
    const alert = screen.getByTestId("package-blocked")
    expect(alert.textContent).toContain("projects: Choose the project's timezone")
    expect(alert.textContent).not.toContain(
        "configurationPackage.workflow.previewRefusalWithoutDetails"
    )
    expect(applyButton().disabled).toBe(true)
})

it("does not use a different task's refused preview as the current blocker", async () => {
    mockApply.mockResolvedValue(accepted("current-task"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("other-task", "FAILED", refusedPreview(["stale blocker"]))
    rerender(<SettingsConfigurationPackage />)
    expect(screen.queryByTestId("package-blocked")).toBeNull()
    expect(applyButton().disabled).toBe(true)
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("looks the task up within the tenant only", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    render(<SettingsConfigurationPackage />)
    await upload()
    const options = mockTaskQuery.mock.calls.at(-1)[0]
    expect(options.variables).toEqual({taskId: "task-p", tenantId: "t1"})
    expect(options.skip).toBe(false)
})

it("applies exactly what was previewed and shows each section's task and reconciliation", async () => {
    const {rerender} = await previewed()
    expect(applyButton().disabled).toBe(false)

    mockApply.mockResolvedValueOnce(accepted("task-a"))
    await apply()
    mockTask = task("task-a", "IN_PROGRESS", null)
    expect(mockApply.mock.calls[1][0].variables).toMatchObject({
        documentId: "doc-1",
        mode: "apply",
    })
    expect(mockApply.mock.calls[1][0].variables.requirements).toEqual(
        mockApply.mock.calls[0][0].variables.requirements
    )
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe("configurationPackage.running")

    mockTask = task("task-a", "SUCCESS", record("applied"))
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.outcome.applied"
    )
    expect(screen.getByTestId("section-tenant-configuration").textContent).toContain("task-tc")
    expect(screen.getByTestId("section-tenant-configuration").textContent).toContain("reconciled")
    expect(screen.getByTestId("section-election-event").textContent).toContain("task-ev")
})

const withProjects = (state: string, extra: Record<string, unknown> = {}) => {
    const applied = record("applied") as any
    applied.application.projects = {
        choice: "import",
        status: {
            state,
            result: {projectId: "p-1", enabledPlugin: true, source: {}, counts: {}},
            ...extra,
        },
        history: {applied: state === "applied"},
    }
    return applied
}

it("binds an Import Projects Apply to its Preview and shows the Gantt without a reload", async () => {
    const view = await previewed()
    mockApply.mockResolvedValueOnce(accepted("task-a"))
    await apply()
    // Legitimate tenant-admin + projects-manage: the default import is sent,
    // naming the exact Preview; nothing elevates the operator.
    expect(mockApply.mock.calls[1][0].variables).toMatchObject({
        mode: "apply",
        projects: "import",
        previewTaskId: "task-p",
    })
    expect(mockPluginRefresh).not.toHaveBeenCalled()
    mockTask = task("task-a", "SUCCESS", withProjects("applied"))
    view.rerender(<SettingsConfigurationPackage />)
    await waitFor(() => expect(mockPluginRefresh).toHaveBeenCalledTimes(1))
    expect(mockUpdateToken).toHaveBeenCalledTimes(1)
    // Once per finished task.
    view.rerender(<SettingsConfigurationPackage />)
    expect(mockPluginRefresh).toHaveBeenCalledTimes(1)
})

it("never refreshes for a refused Projects import or a run without projects-manage", async () => {
    const view = await previewed()
    mockApply.mockResolvedValueOnce(accepted("task-a"))
    await apply()
    const refused = withProjects("blocked", {errors: ["needs projects-manage"]})
    refused.application.outcome = "refused"
    mockTask = task("task-a", "FAILED", refused)
    view.rerender(<SettingsConfigurationPackage />)
    expect(mockPluginRefresh).not.toHaveBeenCalled()
    expect(mockUpdateToken).not.toHaveBeenCalled()
    view.unmount()

    // Without the right the choice is not offered or sent, and no Preview
    // binding is required for the Skip.
    jest.clearAllMocks()
    sessionStorage.clear()
    mockTask = null
    mockAllowed = (permission: string) => permission !== "projects-manage"
    const second = await previewed()
    mockApply.mockResolvedValueOnce(accepted("task-b"))
    await apply()
    expect(mockApply.mock.calls[1][0].variables.projects).toBe("skip")
    // The separate explicit section selection is still bound to this exact Preview.
    expect(mockApply.mock.calls[1][0].variables.previewTaskId).toBe("task-p")
    mockTask = task("task-b", "SUCCESS", record("applied"))
    second.rerender(<SettingsConfigurationPackage />)
    expect(mockPluginRefresh).not.toHaveBeenCalled()
})

it("shows a matching historical receipt without offering another Apply", async () => {
    mockSha = "ab".repeat(32)
    mockApply.mockResolvedValueOnce(accepted("task-repeat"))
    const ui = render(<SettingsConfigurationPackage />)
    await upload()
    const previouslyApplied = {
        taskId: "00000000-0000-4000-8000-000000000001",
        electionEventId: "00000000-0000-4000-8000-000000000002",
        mode: "preview",
    }
    mockTask = task("task-repeat", "SUCCESS", {packageSha256: "ab".repeat(32), previouslyApplied})
    ui.rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toContain(
        "configurationPackage.previouslyApplied"
    )
    expect(screen.getByTestId("package-run").textContent).toContain(
        previouslyApplied.electionEventId
    )
    // The compatibility button stays mounted, but it cannot be used from a receipt.
    const hiddenApply = applyButton()
    expect(hiddenApply.hidden).toBe(true)
    expect(hiddenApply.disabled).toBe(true)
    expect(
        screen.queryByRole("button", {name: "configurationPackage.hub.actions.reviewAndApply"})
    ).toBeNull()
    fireEvent.click(hiddenApply)
    expect(screen.queryByTestId("package-apply-confirm")).toBeNull()
    expect(mockApply.mock.calls.map(([options]) => options.variables.mode)).toEqual(["preview"])
    mockTask = task("task-repeat", "SUCCESS", {packageSha256: "cd".repeat(32), previouslyApplied})
    ui.rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-sha-mismatch")).toBeTruthy()
    expect(screen.getByTestId("package-run").textContent).not.toContain("previouslyApplied")
    mockTask = task("task-repeat", "FAILED", {packageSha256: "ab".repeat(32), previouslyApplied})
    ui.rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.stoppedWithoutRecord"
    )
    mockTask = task("task-repeat", "FAILED", record("failed"))
    ui.rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.outcome.failed"
    )
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("shows a partial failure, and a refusal with what earlier runs applied", async () => {
    mockApply.mockResolvedValue(accepted("task-x"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("task-x", "FAILED", record("failed"))
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.outcome.failed"
    )
    expect(screen.getByTestId("section-tenant-configuration").textContent).toContain("applied")
    expect(screen.getByTestId("section-election-event").textContent).toContain("import failed")
    expect(screen.getByTestId("section-state-tenant-configuration").className).toContain(
        "MuiChip-colorSuccess"
    )
    expect(screen.getByTestId("section-election-event").textContent).toContain("task-ev")

    // The task row of a refused application is FAILED, as windmill writes it.
    mockTask = task("task-x", "FAILED", record("refused"))
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.outcome.refused"
    )
    expect(screen.getByTestId("section-tenant-configuration").textContent).toContain(
        "configurationPackage.earlierApplied"
    )
    expect(screen.getByTestId("section-tenant-configuration").textContent).toContain(
        'configurationPackage.earlierTasks {"tasks":"task-earlier"}'
    )
    expect(applyButton().disabled).toBe(true)
})

it("never resubmits on its own after a failed submission or an unknown outcome", async () => {
    mockApply.mockRejectedValueOnce(new Error("network down"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    expect(screen.getByTestId("package-error").textContent).toContain("network down")
    // The reply was lost, not the request: a task may exist.
    expect(screen.getByTestId("package-error").textContent).toContain(
        "configurationPackage.mayHaveTask"
    )
    rerender(<SettingsConfigurationPackage />)
    expect(mockApply).toHaveBeenCalledTimes(1)

    mockApply.mockResolvedValueOnce({
        data: null,
        errors: [{message: "missing permission"}],
    })
    await upload()
    expect(screen.getByTestId("package-error").textContent).toBe("missing permission")
    expect(mockApply).toHaveBeenCalledTimes(2)

    mockApply.mockResolvedValueOnce(accepted("task-u"))
    await upload()
    mockTask = task("task-u", "FAILED", record("unknown"))
    rerender(<SettingsConfigurationPackage />)
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.outcome.unknown"
    )
    expect(mockApply).toHaveBeenCalledTimes(3)
})

it("resumes the task it was following after a reload in the same tenant", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    const first = render(<SettingsConfigurationPackage />)
    await upload()
    first.unmount()
    mockTaskQuery.mockClear()
    mockTask = task("task-p", "SUCCESS", record("previewed"))
    render(<SettingsConfigurationPackage />)
    expect(mockTaskQuery.mock.calls[0][0].variables).toEqual({
        taskId: "task-p",
        tenantId: "t1",
    })
    expect(screen.getByTestId("package-task").textContent).toContain("task-p")
    // The resumed preview may be applied, for the same document and requirements.
    expect(applyButton().disabled).toBe(false)
})

it("clears the preview approval when the requirements change", async () => {
    await previewed()
    expect(applyButton().disabled).toBe(false)
    showAdvanced()
    fireEvent.click(screen.getByLabelText("census"))
    expect(applyButton().disabled).toBe(true)
    // Changing them back still needs a new preview.
    fireEvent.click(screen.getByLabelText("census"))
    expect(applyButton().disabled).toBe(true)
})

it("clears the preview approval when the document changes", async () => {
    await previewed()
    expect(applyButton().disabled).toBe(false)
    showAdvanced()
    fireEvent.change(screen.getByLabelText("configurationPackage.documentId"), {
        target: {value: "doc-2"},
    })
    expect(applyButton().disabled).toBe(true)
})

it("submits nothing once a permission is lost", async () => {
    const {rerender} = await previewed()
    mockAllowed = false
    rerender(<SettingsConfigurationPackage />)
    expect(screen.queryByTestId("package-apply")).toBeNull()
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("can preview a document uploaded before, as the CLI's --document-id does", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    render(<SettingsConfigurationPackage />)
    showAdvanced()
    fireEvent.change(screen.getByLabelText("configurationPackage.documentId"), {
        target: {value: " doc-9 "},
    })
    await act(async () => {
        fireEvent.click(screen.getByText("configurationPackage.preview"))
    })
    expect(mockApply.mock.calls[0][0].variables).toMatchObject({
        documentId: "doc-9",
        mode: "preview",
    })
})

it("asks for confirmation before applying, and applies nothing when cancelled", async () => {
    await previewed()
    fireEvent.click(applyButton())
    fireEvent.click(screen.getByText("configurationPackage.cancel"))
    expect(mockApply).toHaveBeenCalledTimes(1)
})

describe("after an application ends, Apply needs a fresh preview", () => {
    it.each([
        ["failed", "FAILED"],
        ["unknown", "FAILED"],
        ["refused", "FAILED"],
        ["applied", "SUCCESS"],
    ])("after a %s application", async (outcome, status) => {
        const {rerender} = await previewed()
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        mockTask = task("task-a", status, record(outcome))
        rerender(<SettingsConfigurationPackage />)
        rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(true)
    })

    it("after an apply mutation that was rejected", async () => {
        await previewed()
        mockApply.mockRejectedValueOnce(new Error("timeout"))
        await apply()
        expect(applyButton().disabled).toBe(true)
        expect(screen.getByTestId("package-error").textContent).toContain(
            "configurationPackage.mayHaveTask"
        )
    })
})

it("says plainly when a task stopped without a record, with its last log line", async () => {
    mockApply.mockResolvedValue(accepted("task-f"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    // What update_fail writes: annotations replaced, the reason only in the log.
    mockTask = {
        ...task("task-f", "FAILED", {document_id: null}),
        logs: [
            {created_date: "2026-10-25T00:00:00Z", log_text: "Task started"},
            {
                created_date: "2026-10-25T00:00:01Z",
                log_text:
                    "Error: another configuration package application on this tenant is running",
            },
        ],
    }
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.stoppedWithoutRecord"
    )
    expect(screen.getByTestId("package-last-log").textContent).toContain(
        "another configuration package application on this tenant is running"
    )
    expect(screen.queryByText("configurationPackage.outcome.unknown")).toBeNull()
    expect(applyButton().disabled).toBe(true)
})

const originalRetryRequirements = {
    sections: [
        "tenant-configuration",
        "tenant-settings",
        "role-permissions",
        "admin-accounts",
        "messaging-accounts",
        "election-event",
    ],
    census: "required",
}

const retryNotice = {
    tenantId: "t1",
    packageSha256: "e7".repeat(32),
    requirements: originalRetryRequirements,
}

const retryButton = () =>
    screen.queryByRole("button", {name: "configurationPackage.retryRequirements.preview"})

it("previews the original six requirements with the same protected upload only on an explicit click", async () => {
    mockEncryptedSha = retryNotice.packageSha256
    mockApply.mockResolvedValueOnce(accepted("changed-options"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    for (const section of DEFAULT_REQUIREMENTS.sections.filter(
        (value) => value !== "election-event"
    )) {
        fireEvent.click(screen.getByRole("checkbox", {name: section}))
    }
    await upload()
    expect(mockApply.mock.calls[0][0].variables.requirements.sections).toEqual(["election-event"])
    mockTask = task("changed-options", "FAILED", {packageRetry: retryNotice})
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-retry-outcome").textContent).toContain(
        "configurationPackage.retryRequirements.refused"
    )
    expect(screen.getByTestId("package-retry-requirements").textContent).toContain(
        "configurationPackage.sections.messaging-accounts"
    )
    expect(mockApply).toHaveBeenCalledTimes(1) // polling never restarts an import
    expect(applyButton().disabled).toBe(true)
    mockApply.mockResolvedValueOnce(accepted("fresh-preview"))
    await act(async () => fireEvent.click(retryButton()!))
    expect(mockApply).toHaveBeenCalledTimes(2)
    expect(mockApply.mock.calls[1][0].variables).toEqual({
        tenantId: "t1",
        documentId: "doc-1",
        mode: "preview",
        requirements: originalRetryRequirements,
        projects: "import",
        importSections: DEFAULT_IMPORT_NAMES,
        encryptedPayloadSha256: retryNotice.packageSha256,
    })
    expect(mockManagedApply).not.toHaveBeenCalled()
    showAdvanced()
    expect((screen.getByRole("checkbox", {name: "trustees"}) as HTMLInputElement).checked).toBe(
        false
    )
    expect((screen.getByRole("checkbox", {name: "census"}) as HTMLInputElement).checked).toBe(true)
    expect(applyButton().disabled).toBe(true)
})

it("will not apply if the re-preview read different bytes from the same document", async () => {
    mockApply.mockResolvedValueOnce(accepted("changed-options"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("changed-options", "FAILED", {packageRetry: retryNotice})
    rerender(<SettingsConfigurationPackage />)
    mockApply.mockResolvedValueOnce(accepted("fresh-preview"))
    await act(async () => fireEvent.click(retryButton()!))
    const changed = record("previewed")
    changed.application.packageSha256 = "aa".repeat(32)
    mockTask = task("fresh-preview", "SUCCESS", changed)
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-sha-mismatch")).toBeTruthy()
    expect(applyButton().disabled).toBe(true)
    expect(mockApply).toHaveBeenCalledTimes(2)
    expect(mockManagedApply).not.toHaveBeenCalled()
})

it.each([
    ["a different tenant", {tenantId: "other"}],
    ["different bytes", {packageSha256: "ab".repeat(32)}],
    ["bad saved options", {requirements: {sections: ["not-a-section"], census: "required"}}],
])("does not offer a requirements retry for %s", async (_, override) => {
    mockEncryptedSha = retryNotice.packageSha256
    mockApply.mockResolvedValueOnce(accepted("changed-options"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("changed-options", "FAILED", {packageRetry: {...retryNotice, ...override}})
    rerender(<SettingsConfigurationPackage />)
    expect(retryButton()).toBeNull()
    expect(applyButton().disabled).toBe(true)
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("does not offer the retry on a concurrent, completed, cancelled or different task", async () => {
    mockApply.mockResolvedValueOnce(accepted("changed-options"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    for (const current of [
        task("changed-options", "IN_PROGRESS", {packageRetry: retryNotice}),
        task("changed-options", "CANCELLED", {packageRetry: retryNotice}),
        task("changed-options", "SUCCESS", {...record("applied"), packageRetry: retryNotice}),
        task("changed-options", "FAILED", {previouslyApplied: {}, packageRetry: retryNotice}),
        task("other-task", "FAILED", {packageRetry: retryNotice}),
    ]) {
        mockTask = current
        rerender(<SettingsConfigurationPackage />)
        expect(retryButton()).toBeNull()
        expect(applyButton().disabled).toBe(true)
    }
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("does not allow retry when roster trust, authority or selected document changes", async () => {
    mockApply.mockResolvedValueOnce(accepted("changed-options"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("changed-options", "FAILED", {packageRetry: retryNotice})
    rerender(<SettingsConfigurationPackage />)
    expect(retryButton()).toBeTruthy()
    showAdvanced()
    const entry = screen.getByRole("textbox", {name: "configurationPackage.documentId"})
    fireEvent.change(entry, {target: {value: "different-document"}})
    expect(retryButton()).toBeNull()
    fireEvent.change(entry, {target: {value: "doc-1"}})
    mockRoster = {...managedRoster, active_sha256: null}
    rerender(<SettingsConfigurationPackage />)
    expect((retryButton() as HTMLButtonElement).disabled).toBe(true)
    mockAllowed = false
    rerender(<SettingsConfigurationPackage />)
    expect(retryButton()).toBeNull()
    mockActor = "operator-b"
    mockAllowed = true
    mockRoster = legacyRoster
    rerender(<SettingsConfigurationPackage />)
    expect(retryButton()).toBeNull()
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("treats a CANCELLED task as finished, not running", async () => {
    mockApply.mockResolvedValue(accepted("task-c"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    mockTask = task("task-c", "CANCELLED", {document_id: null})
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-outcome").textContent).toBe(
        "configurationPackage.stoppedWithoutRecord"
    )
    expect(mockStopPolling).toHaveBeenCalled()
    expect((screen.getByTestId("package-upload") as HTMLButtonElement).disabled).toBe(false)
})

describe("a task that cannot be read", () => {
    it.each([
        ["a query error", () => (mockTaskError = new Error("permission denied"))],
        ["no row in this tenant", () => (mockTask = "none")],
    ])("is reported on %s, and can be stopped following", async (_, make) => {
        mockApply.mockResolvedValue(accepted("task-r"))
        const {rerender} = render(<SettingsConfigurationPackage />)
        await upload()
        make()
        rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-outcome").textContent).toContain(
            "configurationPackage.unreadable"
        )
        // Not locked: the operator can upload again or stop following.
        expect((screen.getByTestId("package-upload") as HTMLButtonElement).disabled).toBe(false)
        fireEvent.click(screen.getByTestId("package-stop-following"))
        expect(screen.queryByTestId("package-run")).toBeNull()
        expect(sessionStorage.getItem("configurationPackage.active.t1")).toBeNull()
        expect(mockApply).toHaveBeenCalledTimes(1)
    })
})

it("keeps the history fresh: network-backed, refetched after a submission and when a task ends", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    expect(mockHistoryOptions.mock.calls[0][0].fetchPolicy).toBe("cache-and-network")
    await upload()
    expect(mockRefetch).toHaveBeenCalledTimes(1)
    mockTask = task("task-p", "SUCCESS", record("previewed"))
    rerender(<SettingsConfigurationPackage />)
    expect(mockRefetch).toHaveBeenCalledTimes(2)
})

describe("the SHA-256 entered for an upload", () => {
    const previewWithSha = async (sha: string, recorded: string) => {
        mockSha = sha
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        const view = render(<SettingsConfigurationPackage />)
        await upload()
        const preview = record("previewed") as any
        preview.application.packageSha256 = recorded
        mockTask = task("task-p", "SUCCESS", preview)
        view.rerender(<SettingsConfigurationPackage />)
    }

    it("must be the digest of the package the platform read", async () => {
        await previewWithSha("aa".repeat(32), "bb".repeat(32))
        expect(screen.getByTestId("package-sha-mismatch")).toBeTruthy()
        expect(applyButton().disabled).toBe(true)
    })

    it("allows the application when it matches, in any case", async () => {
        await previewWithSha("AA".repeat(32), "aa".repeat(32))
        expect(screen.queryByTestId("package-sha-mismatch")).toBeNull()
        expect(applyButton().disabled).toBe(false)
    })
})

it("drops a reply that arrives after the tenant changed", async () => {
    let finish: (value: unknown) => void = () => undefined
    mockApply.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)))
    const {rerender} = render(<SettingsConfigurationPackage />)
    fireEvent.click(screen.getByTestId("package-upload"))
    fireEvent.click(screen.getByTestId("drawer-upload"))
    mockTenant = "t2"
    rerender(<SettingsConfigurationPackage />)
    await act(async () => finish(accepted("task-old")))
    expect(screen.queryByTestId("package-run")).toBeNull()
    expect(sessionStorage.getItem("configurationPackage.active.t1")).toBeNull()
    expect(sessionStorage.getItem("configurationPackage.active.t2")).toBeNull()
})

it("restores the remembered requirements after a reload", () => {
    sessionStorage.setItem(
        "configurationPackage.active.t1",
        JSON.stringify({
            taskId: "task-p",
            mode: "preview",
            documentId: "doc-1",
            requirements: {sections: ["trustees"], census: "optional"},
        })
    )
    render(<SettingsConfigurationPackage />)
    expect((screen.getByLabelText("census") as HTMLInputElement).checked).toBe(false)
    expect((screen.getByLabelText("trustees") as HTMLInputElement).checked).toBe(true)
    expect((screen.getByLabelText("election-event") as HTMLInputElement).checked).toBe(false)
    // An entry from before the Projects choice existed chose none.
    expect((screen.getByLabelText("projects") as HTMLInputElement).checked).toBe(false)
})

describe("the import checklist", () => {
    const picker = () => within(screen.getByTestId("package-import-picker"))
    const importBox = (part: string) =>
        picker().getByRole("checkbox", {name: `import ${part}`}) as HTMLInputElement
    const projectsBox = () => screen.getByRole("checkbox", {name: "projects"}) as HTMLInputElement

    it("starts with all nine importable parts ticked except Trustees", () => {
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        const ticked = [
            ...PACKAGE_SECTIONS.filter((section) => section !== "trustees").map(importBox),
            importBox("census"),
            projectsBox(),
        ]
        // Seven sections, the census and Projects: nine ticked.
        expect(ticked).toHaveLength(9)
        for (const input of ticked) expect(input.checked).toBe(true)
        expect(importBox("trustees").checked).toBe(false)
        expect(importBox("trustees").disabled).toBe(false)
        // Message templates and accounts are imported though not required.
        expect(importBox("message-templates").checked).toBe(true)
        expect(importBox("messaging-accounts").checked).toBe(true)
        expect(
            (screen.getByRole("checkbox", {name: "message-templates"}) as HTMLInputElement).checked
        ).toBe(false)
        // The census follows the signed event zip: shown, never toggled alone.
        expect(importBox("census").disabled).toBe(true)
        // One list: each section once, with its import box and, separately,
        // its requirement box; Projects has an import box only.
        expect(picker().getAllByRole("checkbox", {name: /^import /})).toHaveLength(
            PACKAGE_SECTIONS.length + 1
        )
        for (const section of PACKAGE_SECTIONS) {
            expect(picker().getAllByTestId(`package-option-${section}`)).toHaveLength(1)
            expect(picker().getByRole("checkbox", {name: section})).toBeTruthy()
        }
        expect(picker().getAllByTestId("package-option-projects")).toHaveLength(1)
        expect(screen.queryByRole("group", {name: "configurationPackage.requirements"})).toBeNull()
        expect(mockApply).not.toHaveBeenCalled()
    })

    it("sends the ticked parts, not the requirements, and skips Trustees by default", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        render(<SettingsConfigurationPackage />)
        await upload()
        const variables = mockApply.mock.calls[0][0].variables
        expect(variables.importSections).toEqual([
            "tenant-configuration",
            "tenant-settings",
            "role-permissions",
            "admin-accounts",
            "message-templates",
            "messaging-accounts",
            "election-event",
            "census",
        ])
        expect(variables.requirements).toEqual(DEFAULT_REQUIREMENTS)
        expect(
            JSON.parse(sessionStorage.getItem("configurationPackage.active.t1")!).importSections
        ).not.toContain("trustees")
    })

    it("imports Trustees only when ticked, without changing the requirements", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        fireEvent.click(importBox("trustees"))
        expect(importBox("trustees").checked).toBe(true)
        expect((screen.getByRole("checkbox", {name: "trustees"}) as HTMLInputElement).checked).toBe(
            false
        )
        await upload()
        const variables = mockApply.mock.calls[0][0].variables
        expect(variables.importSections).toEqual(ALL_IMPORT_NAMES)
        expect(variables.requirements.sections).not.toContain("trustees")
    })

    it("clears what needs the election event with it, and shows the prerequisite", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        fireEvent.click(importBox("election-event"))
        expect(importBox("election-event").checked).toBe(false)
        expect(importBox("census").checked).toBe(false)
        expect(importBox("messaging-accounts").checked).toBe(false)
        expect(importBox("messaging-accounts").disabled).toBe(true)
        expect(projectsBox().checked).toBe(false)
        expect(projectsBox().disabled).toBe(true)
        expect(
            screen.getAllByText("configurationPackage.importChoice.needsEvent").length
        ).toBeGreaterThan(0)
        await upload()
        const variables = mockApply.mock.calls[0][0].variables
        expect(variables.importSections).toEqual([
            "tenant-configuration",
            "tenant-settings",
            "role-permissions",
            "admin-accounts",
            "message-templates",
        ])
        expect(variables.projects).toBe("skip")
    })

    it("needs a fresh preview after the selection changes, and applies exactly the previewed one", async () => {
        const view = await previewed()
        expect(applyButton().disabled).toBe(false)
        expect(mockApply.mock.calls[0][0].variables.importSections).toEqual(DEFAULT_IMPORT_NAMES)
        showAdvanced()
        fireEvent.click(importBox("trustees"))
        // Another selection is not what was previewed.
        expect(applyButton().disabled).toBe(true)
        expect(screen.getByTestId("package-stale-reason")).toBeTruthy()
        mockApply.mockResolvedValueOnce(accepted("task-p2"))
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-preview-again"))
        })
        expect(mockApply.mock.calls[1][0].variables).toMatchObject({
            mode: "preview",
            importSections: ALL_IMPORT_NAMES,
        })
        mockTask = task("task-p2", "SUCCESS", record("previewed"))
        view.rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(false)
        fireEvent.click(applyButton())
        expect(screen.getByTestId("package-confirm-import").textContent).toContain(
            "configurationPackage.importChoice.summary"
        )
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-apply-confirm"))
        })
        expect(mockApply.mock.calls[2][0].variables).toMatchObject({
            mode: "apply",
            importSections: ALL_IMPORT_NAMES,
            previewTaskId: "task-p2",
        })
    })

    it("reports a skipped Trustees section of an otherwise-present sample as skipped", async () => {
        const view = await previewed()
        const skipped = record("previewed") as any
        skipped.application.selection = DEFAULT_IMPORT_NAMES
        skipped.application.coverage.sections.trustees = {
            state: "present",
            members: ["trustees_public.json"],
        }
        skipped.application.sections.push({
            section: "trustees",
            members: [],
            status: {state: "skipped"},
            history: {submissions: [], inFlight: null, applied: false},
        })
        mockTask = task("task-p", "SUCCESS", skipped)
        view.rerender(<SettingsConfigurationPackage />)
        expect(
            screen
                .getByTestId("package-section-row-trustees")
                .querySelector("[data-badge]")
                ?.getAttribute("data-badge")
        ).toBe("skipped")
        // The run's receipt is the platform's own record of the selection.
        expect(screen.getByTestId("package-run-import").textContent).toContain(
            "configurationPackage.sections.trustees"
        )
        expect(applyButton().disabled).toBe(false)
    })
})

describe("the Projects (Gantt) choice", () => {
    const projectsBox = () => screen.getByRole("checkbox", {name: "projects"}) as HTMLInputElement
    const box = (name: string) => screen.getByRole("checkbox", {name}) as HTMLInputElement

    it("keeps the separate requirement boxes labeled as a strictness check", () => {
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        // Requirements (what the package must carry), not what is imported.
        for (const section of DEFAULT_REQUIREMENTS.sections) {
            expect(box(section).checked).toBe(true)
        }
        expect(box("trustees").checked).toBe(false)
        expect(box("message-templates").checked).toBe(false)
        expect(box("census").checked).toBe(true)
        expect(
            screen.getAllByText("configurationPackage.options.requiredMeans").length
        ).toBeGreaterThan(0)
        expect(mockApply).not.toHaveBeenCalled()
    })

    it("sends the choice with the preview, and a deselected one as skip", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        fireEvent.click(projectsBox())
        expect(projectsBox().checked).toBe(false)
        await upload()
        expect(mockApply.mock.calls[0][0].variables).toMatchObject({
            mode: "preview",
            projects: "skip",
            requirements: DEFAULT_REQUIREMENTS,
        })
        expect(JSON.parse(sessionStorage.getItem("configurationPackage.active.t1")!).projects).toBe(
            "skip"
        )
    })

    it("needs a fresh preview after the choice changes, and applies with the previewed choice", async () => {
        const view = await previewed()
        expect(mockApply.mock.calls[0][0].variables.projects).toBe("import")
        expect(applyButton().disabled).toBe(false)
        showAdvanced()
        fireEvent.click(projectsBox())
        // Another choice is not what was previewed.
        expect(applyButton().disabled).toBe(true)
        expect(screen.getByTestId("package-stale-reason")).toBeTruthy()
        mockApply.mockResolvedValueOnce(accepted("task-p2"))
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-preview-again"))
        })
        expect(mockApply.mock.calls[1][0].variables).toMatchObject({
            mode: "preview",
            projects: "skip",
        })
        mockTask = task("task-p2", "SUCCESS", record("previewed"))
        view.rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(false)
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        expect(mockApply.mock.calls[2][0].variables).toMatchObject({
            mode: "apply",
            projects: "skip",
        })
    })

    it("is not offered, and never sent, without projects-manage", async () => {
        mockAllowed = (permission: string) => permission !== "projects-manage"
        mockApply.mockResolvedValue(accepted("task-p"))
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        expect(projectsBox().checked).toBe(false)
        expect(projectsBox().disabled).toBe(true)
        expect(
            screen.getAllByText("configurationPackage.projects.notPermitted").length
        ).toBeGreaterThan(0)
        await upload()
        expect(mockApply.mock.calls[0][0].variables.projects).toBe("skip")
    })

    it("shows the honest Projects result of a preview and of an apply", async () => {
        const preview = record("previewed") as any
        preview.application.projects = {
            choice: "import",
            status: {
                state: "previewed",
                preview: {
                    projectId: "p-1",
                    projectExists: false,
                    name: "General election",
                    source: {},
                    counts: {create: 4, update: 0, unchanged: 0, delete: 0, kept: 0},
                    pluginEnabled: false,
                    identical: false,
                },
            },
            history: {applied: false},
        }
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        const view = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task("task-p", "SUCCESS", preview)
        view.rerender(<SettingsConfigurationPackage />)
        const result = screen.getByTestId("package-projects-result")
        expect(result.getAttribute("data-state")).toBe("previewed")
        expect(result.textContent).toContain("configurationPackage.projects.willEnable")
        expect(result.textContent).toContain('"create":4')
        fireEvent.click(applyButton())
        expect(screen.getByTestId("package-confirm-projects").textContent).toContain(
            "configurationPackage.projects.state.previewed"
        )
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-apply-confirm"))
        })
        const failed = record("applied") as any
        failed.application.projects = {
            choice: "import",
            status: {state: "failed", error: "Projects storage failed; nothing was imported"},
            history: {applied: false},
        }
        mockTask = task("task-a", "FAILED", failed)
        view.rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-projects-result").getAttribute("data-state")).toBe(
            "failed"
        )
        expect(screen.getByTestId("package-projects-retry")).toBeTruthy()
    })

    it("refuses Apply when the chosen Projects import is blocked", async () => {
        const preview = record("previewed") as any
        preview.application.projects = {
            choice: "import",
            status: {state: "blocked", errors: ["line 3: unknown election"]},
        }
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        const view = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task("task-p", "SUCCESS", preview)
        view.rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(true)
        expect(screen.getByTestId("package-projects-result").textContent).toContain(
            "line 3: unknown election"
        )
    })

    const projectsBadgeOf = () =>
        screen
            .getByTestId("package-section-row-projects")
            .querySelector("[data-badge]")
            ?.getAttribute("data-badge")

    /** A finished Preview whose record carries this Projects part. */
    const previewWithProjects = async (projects: unknown) => {
        const preview = record("previewed") as any
        preview.application.projects = projects
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        const view = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task("task-p", "SUCCESS", preview)
        view.rerender(<SettingsConfigurationPackage />)
        return view
    }

    it("shows Projects as the ninth Sections row and rail item, with its counts and zone", async () => {
        await previewWithProjects({
            choice: "import",
            status: {
                state: "previewed",
                preview: {
                    projectId: "p-1",
                    projectExists: false,
                    name: "Overseas voting",
                    timezone: "Asia/Manila",
                    timezoneSource: "signed-event-primary",
                    source: {},
                    counts: {create: 35, update: 0, unchanged: 0, delete: 0, kept: 0},
                    pluginEnabled: true,
                    identical: false,
                },
            },
            history: {applied: false},
        })
        const rows = screen.getByTestId("package-section-rows")
        const names = Array.from(rows.querySelectorAll("[data-testid^=package-section-row-]"))
            .map((row) => row.getAttribute("data-testid"))
            .filter((id) => !id?.endsWith("-summary"))
        expect(names).toEqual([
            ...PACKAGE_SECTIONS.map((section) => `package-section-row-${section}`),
            "package-section-row-projects",
        ])
        expect(projectsBadgeOf()).toBe("willChange")
        expect(screen.getByTestId("package-section-row-projects-summary").textContent).toContain(
            '"create":35'
        )
        expect(screen.getByTestId("package-rail-projects")).toBeTruthy()
        fireEvent.click(screen.getByTestId("package-section-row-projects"))
        const panel = screen.getByTestId("package-section-panel-projects")
        expect(panel.textContent).toContain('"n":9,"total":9')
        expect(
            within(panel).getByTestId("package-projects-timezone-resolved").textContent
        ).toContain("configurationPackage.projects.timezoneSource.signed-event-primary")
        expect(panel.textContent).toContain('"zone":"Asia/Manila"')
        // Never a wire section.
        expect(mockApply.mock.calls[0][0].variables.importSections).not.toContain("projects")
    })

    it("shows a deselected Projects import as skipped, and an absent schedule as not in the package", async () => {
        const view = await previewWithProjects({
            choice: "skip",
            status: {state: "not-selected"},
        })
        expect(projectsBadgeOf()).toBe("skipped")
        view.unmount()
        mockTask = null
        sessionStorage.clear()
        await previewWithProjects({
            choice: "import",
            status: {state: "no-schedule", reason: "The package carries no election event"},
        })
        // Optional and absent: reported, never a blocker.
        expect(projectsBadgeOf()).toBe("notInPackage")
        expect(applyButton().disabled).toBe(false)
    })

    it("reports a Projects failure apart from the sections it followed, in safe text", async () => {
        const view = await previewed()
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        const failed = record("applied") as any
        failed.application.outcome = "failed"
        failed.application.projects = {
            choice: "import",
            status: {
                state: "failed",
                error: `The Projects import failed and was rolled back token=${"A".repeat(40)}`,
            },
            history: {applied: false},
        }
        mockTask = task("task-a", "FAILED", failed)
        view.rerender(<SettingsConfigurationPackage />)
        // The sections before it stay applied; Projects alone failed.
        const badge = (section: string) =>
            screen
                .getByTestId(`package-section-row-${section}`)
                .querySelector("[data-badge]")
                ?.getAttribute("data-badge")
        expect(badge("tenant-configuration")).toBe("applied")
        expect(badge("election-event")).toBe("applied")
        expect(projectsBadgeOf()).toBe("failed")
        const summary = screen.getByTestId("package-section-row-projects-summary").textContent
        expect(summary).toContain("The Projects import failed")
        expect(summary).toContain("[redacted]")
        expect(summary).not.toContain("A".repeat(40))
        expect(screen.getByTestId("package-projects-result").textContent).not.toContain(
            "A".repeat(40)
        )
        expect(screen.getByTestId("package-projects-retry")).toBeTruthy()
    })

    const projectsOnlyPreview = () => {
        const preview = record("previewed") as any
        for (const section of preview.application.sections) {
            section.status = {
                state: "unchanged",
                preview: {needsApply: false, changes: [], blockers: []},
            }
        }
        preview.application.projects = {
            choice: "import",
            status: {
                state: "previewed",
                preview: {
                    projectId: "p-1",
                    projectExists: false,
                    name: "Overseas voting",
                    source: {},
                    counts: {create: 3, update: 0, unchanged: 0, delete: 0, kept: 0},
                    pluginEnabled: true,
                    identical: false,
                },
            },
            history: {applied: false},
        }
        return preview
    }

    it("counts, lists and tabulates a preview that changes only Projects", async () => {
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        const view = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task("task-p", "SUCCESS", projectsOnlyPreview())
        view.rerender(<SettingsConfigurationPackage />)
        // The summary count includes Projects.
        expect(screen.getByText('configurationPackage.toChange {"count":1}')).toBeTruthy()
        // The result table's ninth, display-only row.
        const row = screen.getByTestId("section-projects")
        expect(row.textContent).toContain("configurationPackage.projects.title")
        expect(screen.getByTestId("section-state-projects").textContent).toContain(
            "configurationPackage.projects.state.previewed"
        )
        expect(within(row).getByTestId("section-details-projects").textContent).toContain(
            '"create":3'
        )
        fireEvent.click(applyButton())
        // Not "nothing to change": Projects is listed, after the sections.
        expect(screen.queryByText("configurationPackage.nothingToChange")).toBeNull()
        expect(screen.getByTestId("package-proposed-projects")).toBeTruthy()
        const order = screen.getByTestId("package-confirm-order")
        expect(Array.from(order.querySelectorAll("li")).map((li) => li.textContent)).toEqual([
            "configurationPackage.projects.title",
        ])
        // Never a wire section.
        expect(mockApply.mock.calls[0][0].variables.importSections).not.toContain("projects")
    })

    it("shows an unconfirmed Projects import as not known in the run, the table and the retry", async () => {
        const view = await previewed()
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        // The record says applied; its task row does not confirm it.
        mockTask = task("task-a", "FAILED", withProjects("applied"))
        view.rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-projects-result").getAttribute("data-state")).toBe(
            "unknown"
        )
        expect(screen.getByTestId("section-state-projects").textContent).toContain(
            "configurationPackage.projects.state.unknown"
        )
        expect(screen.getByTestId("package-projects-retry")).toBeTruthy()
        expect(projectsBadgeOf()).toBe("notConfirmed")
    })

    it("does not call a timezone needed once a later preview resolved it", async () => {
        const view = await previewWithProjects({
            choice: "import",
            status: {state: "needs-timezone", errors: ["no zone"]},
        })
        expect(screen.getByTestId("package-projects-timezone-help").textContent).toBe(
            "configurationPackage.projects.timezoneNeeded"
        )
        fireEvent.change(screen.getByTestId("package-projects-timezone-select"), {
            target: {value: "Asia/Manila"},
        })
        mockApply.mockResolvedValueOnce(accepted("task-p2"))
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-preview-again"))
        })
        expect(mockApply.mock.calls[1][0].variables.projectsTimezone).toBe("Asia/Manila")
        const resolved = projectsOnlyPreview()
        resolved.application.projects.status.preview.timezone = "Asia/Manila"
        resolved.application.projects.status.preview.timezoneSource = "operator"
        resolved.application.projects.timezone = "Asia/Manila"
        mockTask = task("task-p2", "SUCCESS", resolved)
        view.rerender(<SettingsConfigurationPackage />)
        // The explicit choice stays visible and changeable, but nothing is "needed".
        expect(screen.getByTestId("package-projects-timezone-help").textContent).toBe(
            "configurationPackage.projects.timezoneChosen"
        )
        expect(screen.queryByText("configurationPackage.projects.timezoneNeeded")).toBeNull()
    })
})

describe("the options' information buttons", () => {
    const picker = () => within(screen.getByTestId("package-import-picker"))

    it("explain a row on keyboard focus and on click, without toggling its checkbox", async () => {
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        // No always-visible per-checkbox helper paragraphs.
        expect(screen.queryByText("configurationPackage.importChoice.trusteesHelp")).toBeNull()
        expect(screen.queryByText("configurationPackage.importChoice.censusHelp")).toBeNull()
        expect(screen.queryByText("configurationPackage.projects.help")).toBeNull()
        const trustees = picker().getByRole("checkbox", {
            name: "import trustees",
        }) as HTMLInputElement
        const help = picker().getByTestId("package-option-help-trustees")
        // A real button, after the label, outside it.
        expect(help.tagName).toBe("BUTTON")
        expect(help.closest("label")).toBeNull()
        expect(help.getAttribute("aria-label")).toContain("configurationPackage.options.about")
        // Keyboard focus shows the help.
        fireEvent.keyDown(document.body, {key: "Tab"})
        act(() => help.focus())
        expect((await screen.findByRole("tooltip")).textContent).toContain(
            "configurationPackage.importChoice.trusteesHelp"
        )
        expect(trustees.checked).toBe(false)
        // A click (or tap) toggles it and never the checkbox.
        fireEvent.click(help)
        fireEvent.click(help)
        expect(trustees.checked).toBe(false)
        expect(trustees.disabled).toBe(false)
    })

    it("offers one information button per row, Projects and the census included", () => {
        render(<SettingsConfigurationPackage />)
        showAdvanced()
        for (const row of [...PACKAGE_SECTIONS, "census", "projects", "required"]) {
            expect(picker().getByTestId(`package-option-help-${row}`)).toBeTruthy()
        }
    })
})

it("names a nested member's container", async () => {
    mockApply.mockResolvedValue(accepted("task-p"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    const preview = record("previewed") as any
    preview.application.coverage.members.push({
        container: "official_election_setup.zip",
        path: "export_election_event-e1.json",
        sha256: "22".repeat(32),
        size: 10,
        disposition: {kind: "applied", section: "election-event"},
    })
    mockTask = task("task-p", "SUCCESS", preview)
    rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-members").textContent).toContain(
        "official_election_setup.zip › export_election_event-e1.json"
    )
})

it("shows what applying would change before the confirmation, names and keys only", async () => {
    mockApply.mockResolvedValueOnce(accepted("task-p"))
    const {rerender} = render(<SettingsConfigurationPackage />)
    await upload()
    // The changes in configuration_package_sections.rs's own shapes.
    const section = (name: string, changes: unknown) => ({
        section: name,
        members: [],
        status: {
            state: "previewed",
            preview: {needsApply: true, changes, blockers: []},
        },
        history: {submissions: [], applied: false},
    })
    const preview = record("previewed") as any
    preview.application.sections = [
        section("tenant-settings", [
            {
                field: "displayName",
                action: "update",
                from: "Old",
                to: "New Commission",
            },
        ]),
        section("role-permissions", [
            {group: "admin", action: "update", add: ["tenant-write"], remove: []},
        ]),
        section("admin-accounts", [
            {
                username: "operator.one",
                group: "admin",
                action: "create",
                password: "hunter2",
            },
        ]),
    ]
    mockTask = task("task-p", "SUCCESS", preview)
    rerender(<SettingsConfigurationPackage />)
    fireEvent.click(applyButton())
    const proposed = screen.getByTestId("package-proposed-changes").textContent
    expect(proposed).toContain("displayName · update · Old → New Commission")
    expect(proposed).toContain("admin · update · add: tenant-write")
    expect(proposed).toContain("operator.one / admin · create")
    expect(proposed).not.toContain("hunter2")
    expect(mockApply).toHaveBeenCalledTimes(1)
})

describe("a failed or uncertain submission never brings an old preview's Apply back", () => {
    it.each([
        ["rejected", () => mockApply.mockRejectedValueOnce(new Error("timeout"))],
        [
            "answered with errors",
            () =>
                mockApply.mockResolvedValueOnce({
                    data: null,
                    errors: [{message: "denied"}],
                }),
        ],
        ["answered without a task", () => mockApply.mockResolvedValueOnce({data: {}})],
    ])("after an apply %s, on a reload", async (_, fail) => {
        const view = await previewed()
        fail()
        await apply()
        expect(applyButton().disabled).toBe(true)
        expect(sessionStorage.getItem("configurationPackage.active.t1")).toBeNull()
        view.unmount()
        render(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(true)
        expect(screen.queryByTestId("package-run")).toBeNull()
    })

    it("after a rejected apply, on switching tenants away and back", async () => {
        const view = await previewed()
        mockApply.mockRejectedValueOnce(new Error("timeout"))
        await apply()
        mockTenant = "t2"
        view.rerender(<SettingsConfigurationPackage />)
        mockTenant = "t1"
        view.rerender(<SettingsConfigurationPackage />)
        view.rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(true)
    })

    it("after a reply dropped by a tenant switch", async () => {
        const view = await previewed()
        let finish: (value: unknown) => void = () => undefined
        mockApply.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)))
        fireEvent.click(applyButton())
        fireEvent.click(screen.getByTestId("package-apply-confirm"))
        mockTenant = "t2"
        view.rerender(<SettingsConfigurationPackage />)
        await act(async () => finish(accepted("task-a")))
        mockTenant = "t1"
        view.rerender(<SettingsConfigurationPackage />)
        view.rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(true)
    })
})

const finishManagedPreview = (overrides: Record<string, unknown> = {}) => {
    const annotated = record("previewed")
    Object.assign(annotated.application, {
        managedRosterBinding: {
            sha256: rosterSha,
            generation: 1,
            requiredApprovals: 2,
        },
        managedRequirements: DEFAULT_REQUIREMENTS,
        ...overrides,
    })
    mockTask = task("task-p", "SUCCESS", annotated)
}

it("uses the exact successful server-bound Preview only after managed Apply confirmation", async () => {
    mockRoster = managedRoster
    const view = await previewed()
    expect(applyButton().disabled).toBe(true)
    finishManagedPreview()
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(false)
    fireEvent.click(applyButton())
    expect(mockManagedApply).not.toHaveBeenCalled()
    mockManagedApply.mockResolvedValueOnce(accepted("task-a"))
    await act(async () => {
        const confirm = screen.getByTestId("package-apply-confirm")
        fireEvent.click(confirm)
        fireEvent.click(confirm)
    })
    expect(mockManagedApply).toHaveBeenCalledTimes(1)
    expect(mockManagedApply).toHaveBeenCalledWith({
        variables: {
            tenantId: "t1",
            documentId: "doc-1",
            requirements: DEFAULT_REQUIREMENTS,
            previewTaskId: "task-p",
            projects: "import",
            importSections: DEFAULT_IMPORT_NAMES,
        },
    })
    expect(mockApply).toHaveBeenCalledTimes(1)
})

const finishPortablePreview = (sha: string | null = "a5".repeat(32), changes?: unknown[]) => {
    const annotated = record("previewed")
    annotated.application.coverage = {
        ...annotated.application.coverage,
        sections: {
            ...annotated.application.coverage.sections,
            ...({
                "messaging-accounts": {
                    state: "present",
                    members: ["tenant_messaging_accounts.json"],
                },
            } as Record<string, {state: string; members: string[]}>),
        },
    }
    Object.assign(annotated.application, {
        managedRequirements: DEFAULT_REQUIREMENTS,
        ...(sha === null ? {} : {messagingPlanSha256: sha}),
    })
    if (changes) {
        annotated.application.sections.push({
            section: "messaging-accounts",
            members: ["tenant_messaging_accounts.json"],
            status: {state: "previewed", preview: {needsApply: true, changes, blockers: []}},
        })
    }
    mockTask = task("task-p", "SUCCESS", annotated)
}

it.each(["not_enabled", "site_pinned"] as const)(
    "uses the exact successful Preview for portable messaging in %s mode",
    async (mode) => {
        mockRoster = {
            ...legacyRoster,
            mode,
            active_sha256: mode === "site_pinned" ? rosterSha : null,
        }
        const view = await previewed()
        finishPortablePreview()
        view.rerender(<SettingsConfigurationPackage />)
        expect(applyButton().disabled).toBe(false)
        mockManagedApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        expect(mockManagedApply).toHaveBeenCalledWith({
            variables: {
                tenantId: "t1",
                documentId: "doc-1",
                requirements: DEFAULT_REQUIREMENTS,
                previewTaskId: "task-p",
                projects: "import",
                importSections: DEFAULT_IMPORT_NAMES,
            },
        })
        expect(mockManagedApply).toHaveBeenCalledTimes(1)
        expect(mockApply).toHaveBeenCalledTimes(1)
        expect(mockRosterRead).not.toHaveBeenCalled()
    }
)

it("warns about a portable replacement in Preview and explicit Apply confirmation", async () => {
    const view = await previewed()
    finishPortablePreview(undefined, [
        {reference: "package:ses", action: "replace", channel: "EMAIL", provider: "AWS_SES"},
    ])
    view.rerender(<SettingsConfigurationPackage />)
    const warning = "configurationPackage.messagingReplaceWarning"
    expect(within(screen.getByTestId("section-messaging-accounts")).getByText(warning)).toBeTruthy()
    expect(applyButton().disabled).toBe(false)
    expect(mockManagedApply).not.toHaveBeenCalled()
    await act(async () => fireEvent.click(applyButton()))
    expect(within(screen.getByRole("dialog")).getByText(warning)).toBeTruthy()
    expect(mockManagedApply).not.toHaveBeenCalled()
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("fails before Apply when a portable Preview has no server recipient-plan receipt", async () => {
    const view = await previewed()
    finishPortablePreview(null)
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(true)
    expect(mockManagedApply).not.toHaveBeenCalled()
    expect(mockApply).toHaveBeenCalledTimes(1)
})

it("does not reuse another actor's portable Preview", async () => {
    const view = await previewed()
    finishPortablePreview()
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(false)
    mockActor = "operator-b"
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(true)
    expect(mockManagedApply).not.toHaveBeenCalled()
})

it("drops a managed Preview when confirmation refetch observes a rotated roster", async () => {
    mockRoster = managedRoster
    const view = await previewed()
    finishManagedPreview()
    view.rerender(<SettingsConfigurationPackage />)
    mockRosterRead.mockResolvedValueOnce({
        ...managedRoster,
        generation: "2",
        active_sha256: "b2".repeat(32),
    })
    await apply()
    expect(mockManagedApply).not.toHaveBeenCalled()
    expect(mockApply).toHaveBeenCalledTimes(1)
    expect(screen.getByTestId("package-error").textContent).toBe(
        "configurationPackage.roster.previewAgain"
    )
    expect(screen.queryByTestId("package-run")).toBeNull()
})

it("does not consider an old trust binding applicable after observing another generation", async () => {
    mockRoster = managedRoster
    const view = await previewed()
    finishManagedPreview()
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(false)
    mockRoster = {...managedRoster, generation: "2"}
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(true)
    expect(screen.getByText("configurationPackage.roster.previewAgain")).toBeTruthy()
    expect(mockManagedApply).not.toHaveBeenCalled()
})

it.each([null, {...managedRoster, generation: "0", active_sha256: null}])(
    "blocks starting a package upload until receiver trust is ready (%p)",
    (status) => {
        mockRoster = status
        render(<SettingsConfigurationPackage />)
        expect((screen.getByTestId("package-upload") as HTMLButtonElement).disabled).toBe(true)
        expect(mockApply).not.toHaveBeenCalled()
    }
)

it("keeps imported ZIP history readable but will not apply a restored managed preview", async () => {
    mockRoster = managedRoster
    const view = await previewed()
    finishManagedPreview()
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(false)
    view.unmount()
    render(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-task").textContent).toContain("task-p")
    expect(applyButton().disabled).toBe(true)
    expect(mockManagedApply).not.toHaveBeenCalled()
})

it("does not reuse a successful managed Preview when the signed-in actor switches in the same tenant", async () => {
    mockRoster = managedRoster
    const view = await previewed()
    finishManagedPreview()
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(false)
    mockActor = "operator-b"
    view.rerender(<SettingsConfigurationPackage />)
    expect(applyButton().disabled).toBe(true)
    expect(mockManagedApply).not.toHaveBeenCalled()
    mockActor = ""
    view.rerender(<SettingsConfigurationPackage />)
    expect(screen.getByTestId("package-not-permitted")).toBeTruthy()
})

const expectDisabledLikeApply = (upload: HTMLButtonElement) => {
    expect(upload.disabled).toBe(true)
    expect(upload.classList.contains("Mui-disabled")).toBe(true)
    const uploadStyle = window.getComputedStyle(upload)
    const reference = window.getComputedStyle(applyButton())
    expect(applyButton().disabled).toBe(true)
    expect([uploadStyle.backgroundColor, uploadStyle.color, uploadStyle.border]).toEqual([
        reference.backgroundColor,
        reference.color,
        reference.border,
    ])
    expect(uploadStyle.backgroundColor).toBe("rgba(15, 5, 76, 0.4)")
}

it("keeps managed trust roster-only and unlocks ZIP/document selection only after active status", async () => {
    mockRoster = {...managedRoster, generation: "0", active_sha256: null}
    const page = () => (
        <ThemeProvider theme={adminTheme}>
            <SettingsConfigurationPackage />
        </ThemeProvider>
    )
    const view = render(page())
    const upload = screen.getByTestId("package-upload") as HTMLButtonElement
    expect(upload.disabled).toBe(true)
    expectDisabledLikeApply(upload)
    expect(upload.getAttribute("aria-describedby")).toBeTruthy()
    fireEvent.click(upload)
    expect(screen.queryByTestId("package-upload-drawer")).toBeNull()
    showAdvanced()
    const documentId = screen.getByRole("textbox", {
        name: "configurationPackage.signedDocumentId",
    }) as HTMLInputElement
    expect(documentId.disabled).toBe(true)
    expect(screen.getByRole("checkbox", {name: "census"})).toBeTruthy()
    expect(screen.queryByText("configurationPackage.legacySetup")).toBeNull()
    expect(screen.queryByTestId("configuration-signing")).toBeNull()

    mockRoster = managedRoster
    view.rerender(page())
    expect(upload.disabled).toBe(false)
    expect(documentId.disabled).toBe(false)
    expect(screen.queryByText("configurationPackage.legacySetup")).toBeNull()
    fireEvent.change(documentId, {target: {value: "existing-zip"}})
    mockApply.mockResolvedValueOnce(accepted("task-doc"))
    await act(async () =>
        fireEvent.click(screen.getByRole("button", {name: "configurationPackage.preview"}))
    )
    expect(mockApply).toHaveBeenCalledWith({
        variables: {
            tenantId: "t1",
            documentId: "existing-zip",
            mode: "preview",
            requirements: DEFAULT_REQUIREMENTS,
            projects: "import",
            importSections: DEFAULT_IMPORT_NAMES,
        },
    })
    expect(mockManagedApply).not.toHaveBeenCalled()
    // A running preview uses the same existing disabled style as pending trust.
    expectDisabledLikeApply(upload)
})

it("never flashes a legacy trust or document choice while receiver status is unknown", () => {
    mockRoster = null
    const view = render(<SettingsConfigurationPackage />)
    expect(screen.getByRole("region", {name: "configurationPackage.advanced"})).toBeTruthy()
    expect(screen.queryByText("configurationPackage.legacySetup")).toBeNull()
    expect(screen.queryByRole("textbox", {name: "configurationPackage.documentId"})).toBeNull()
    mockRoster = {...legacyRoster, mode: "unavailable"}
    view.rerender(<SettingsConfigurationPackage />)
    expect(screen.queryByText("configurationPackage.legacySetup")).toBeNull()
})

const mockElectionRefresh = jest.fn()
/**
 * The import listener refreshes the operator's token before it refetches
 * (meta#15594), so the refresh lands after pending promises settle. Let them
 * settle before asserting either way.
 */
const settleImportRefresh = () => act(() => new Promise<void>((done) => setTimeout(done, 0)))
function ScreenWithElectionRefresh() {
    useConfigurationPackageElectionRefresh(mockElectionRefresh)
    return <SettingsConfigurationPackage />
}

it("refreshes elections only once for the successful matching Apply, not upload, preview, queued or failed tasks", async () => {
    mockApply.mockResolvedValueOnce(accepted("task-p"))
    const ui = render(<ScreenWithElectionRefresh />)
    await upload()
    expect(mockElectionRefresh).not.toHaveBeenCalled()
    mockTask = task("task-p", "SUCCESS", record("previewed"))
    ui.rerender(<ScreenWithElectionRefresh />)
    expect(mockElectionRefresh).not.toHaveBeenCalled()
    mockApply.mockResolvedValueOnce(accepted("task-a"))
    await apply()
    for (const row of [
        task("old-unrelated", "SUCCESS", record("applied")),
        task("task-a", "IN_PROGRESS", null),
        task("task-a", "FAILED", record("failed")),
        task("task-a", "SUCCESS", record("refused")),
    ]) {
        mockTask = row
        ui.rerender(<ScreenWithElectionRefresh />)
        await settleImportRefresh()
        expect(mockElectionRefresh).not.toHaveBeenCalled()
    }
    mockTask = task("task-a", "SUCCESS", record("applied"))
    ui.rerender(<ScreenWithElectionRefresh />)
    await settleImportRefresh()
    expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
    mockTask = task("task-a", "SUCCESS", record("applied"))
    ui.rerender(<ScreenWithElectionRefresh />)
    await settleImportRefresh()
    expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
    ui.unmount()
    render(<ScreenWithElectionRefresh />)
    await settleImportRefresh()
    expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
})

it("does not refresh another tenant or actor, or replay another operator's recalled Apply", async () => {
    mockApply.mockResolvedValueOnce(accepted("task-p"))
    const ui = render(<ScreenWithElectionRefresh />)
    await upload()
    mockTask = task("task-p", "SUCCESS", record("previewed"))
    ui.rerender(<ScreenWithElectionRefresh />)
    mockApply.mockResolvedValueOnce(accepted("task-a"))
    await apply()
    mockTask = task("task-a", "SUCCESS", record("applied"))
    mockTenant = "t2"
    ui.rerender(<ScreenWithElectionRefresh />)
    notifyConfigurationPackageElectionImported({
        tenantId: "t1",
        actor: "operator-a",
    })
    await settleImportRefresh()
    expect(mockElectionRefresh).not.toHaveBeenCalled()
    mockTenant = "t1"
    mockActor = "operator-b"
    ui.rerender(<ScreenWithElectionRefresh />)
    notifyConfigurationPackageElectionImported({
        tenantId: "t1",
        actor: "operator-a",
    })
    await settleImportRefresh()
    expect(mockElectionRefresh).not.toHaveBeenCalled()
    mockActor = "operator-a"
    ui.rerender(<ScreenWithElectionRefresh />)
    await settleImportRefresh()
    expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
})

function PersistentNavigation({settings}: {settings: boolean}) {
    usePendingConfigurationPackageRefresh()
    useConfigurationPackageElectionRefresh(mockElectionRefresh)
    return settings ? <SettingsConfigurationPackage /> : <div>Another route</div>
}

it("watches the real accepted Apply in persistent navigation after Settings unmounts, only in the operator scope", async () => {
    jest.useFakeTimers()
    try {
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        const ui = render(<PersistentNavigation settings />)
        expect(mockMenuPoll).not.toHaveBeenCalled()
        await upload()
        mockTask = task("task-p", "SUCCESS", record("previewed"))
        ui.rerender(<PersistentNavigation settings />)
        expect(mockMenuPoll).not.toHaveBeenCalled()
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        expect(mockElectionRefresh).not.toHaveBeenCalled()
        expect(mockMenuPoll).toHaveBeenCalledTimes(1)

        ui.rerender(<PersistentNavigation settings={false} />)
        expect(screen.getByText("Another route")).toBeTruthy()
        mockTask = task("task-a", "SUCCESS", record("applied"))
        mockTenant = "other-tenant"
        ui.rerender(<PersistentNavigation settings={false} />)
        await act(async () => jest.advanceTimersByTime(10000))
        expect(mockMenuPoll).toHaveBeenCalledTimes(1)
        expect(mockElectionRefresh).not.toHaveBeenCalled()

        mockTenant = "t1"
        mockActor = "different-operator"
        ui.rerender(<PersistentNavigation settings={false} />)
        await act(async () => jest.advanceTimersByTime(10000))
        expect(mockMenuPoll).toHaveBeenCalledTimes(1)
        expect(mockElectionRefresh).not.toHaveBeenCalled()

        mockActor = "operator-a"
        await act(async () => {
            ui.rerender(<PersistentNavigation settings={false} />)
        })
        expect(mockMenuPoll).toHaveBeenCalledTimes(2)
        expect(mockMenuPoll.mock.calls.at(-1)?.[0]).toMatchObject({
            variables: {tenantId: "t1", taskId: "task-a"},
        })
        expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
        await act(async () => jest.advanceTimersByTime(15000))
        ui.unmount()
        render(<PersistentNavigation settings={false} />)
        expect(mockMenuPoll).toHaveBeenCalledTimes(2)
        expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
    } finally {
        jest.useRealTimers()
    }
})

it("drops an in-flight successful Apply reply after the operator changes routes and identity", async () => {
    let respond!: (value: {data: {sequent_backend_tasks_execution: unknown[]}}) => void
    mockMenuPoll.mockImplementationOnce(
        () =>
            new Promise((resolve) => {
                respond = resolve
            })
    )
    mockApply.mockResolvedValueOnce(accepted("task-p"))
    const ui = render(<PersistentNavigation settings />)
    await upload()
    mockTask = task("task-p", "SUCCESS", record("previewed"))
    ui.rerender(<PersistentNavigation settings />)
    mockApply.mockResolvedValueOnce(accepted("task-a"))
    await apply()
    expect(mockMenuPoll).toHaveBeenCalledTimes(1)
    mockActor = "operator-b"
    ui.rerender(<PersistentNavigation settings={false} />)
    const result = task("task-a", "SUCCESS", record("applied"))
    await act(async () => {
        respond({data: {sequent_backend_tasks_execution: [result]}})
    })
    expect(mockElectionRefresh).not.toHaveBeenCalled()
    expect(mockMenuPoll).toHaveBeenCalledTimes(1)
    mockActor = "operator-a"
    mockTask = result
    await act(async () => {
        ui.rerender(<PersistentNavigation settings={false} />)
    })
    expect(mockElectionRefresh).toHaveBeenCalledTimes(1)
})

describe("configuration package hub layout", () => {
    it("names exactly the grants the operator lacks, without page controls", () => {
        mockAllowed = (permission) => permission !== "trustee-create" && permission !== "role-write"
        render(<SettingsConfigurationPackage />)
        const missing = screen.getByTestId("package-missing-permissions").textContent ?? ""
        expect(missing).toContain("role-write, trustee-create")
        expect(missing).not.toContain("tenant-write")
        expect(screen.queryByTestId("package-upload")).toBeNull()
        expect(screen.queryByTestId("package-rail")).toBeNull()
    })

    it("rails Overview, the eight sections in apply order, Projects, Signing trust and History", () => {
        render(<SettingsConfigurationPackage />)
        const rail = screen.getByTestId("package-rail")
        const ids = Array.from(rail.querySelectorAll("[data-testid^='package-rail-']")).map(
            (item) => item.getAttribute("data-testid")
        )
        expect(ids).toEqual([
            "package-rail-overview",
            "package-rail-tenant-configuration",
            "package-rail-tenant-settings",
            "package-rail-role-permissions",
            "package-rail-admin-accounts",
            "package-rail-trustees",
            "package-rail-message-templates",
            "package-rail-messaging-accounts",
            "package-rail-election-event",
            "package-rail-projects",
            "package-rail-trust",
            "package-rail-history",
        ])
        expect(screen.getByTestId("package-rail-overview").getAttribute("aria-current")).toBe(
            "page"
        )
        fireEvent.click(screen.getByTestId("package-rail-trustees"))
        expect(screen.getByTestId("package-section-panel-trustees")).toBeTruthy()
        expect(screen.getByTestId("package-rail-trustees").getAttribute("aria-current")).toBe(
            "page"
        )
        fireEvent.click(screen.getByTestId("package-rail-trust"))
        expect(screen.getByTestId("package-trust-panel")).toBeTruthy()
        fireEvent.click(screen.getByTestId("package-rail-history"))
        expect(screen.getByTestId("package-history")).toBeTruthy()
    })

    it("offers Review and apply for a ready preview, behind the confirmation", async () => {
        await previewed()
        expect(applyButton().textContent).toBe("configurationPackage.hub.actions.reviewAndApply")
        expect(applyButton().disabled).toBe(false)
        expect(applyButton().hidden).toBe(false)
        fireEvent.click(applyButton())
        expect(screen.getByTestId("package-apply-confirm")).toBeTruthy()
        expect(mockApply.mock.calls.map(([options]) => options.variables.mode)).toEqual(["preview"])
    })

    it("offers only Import fixed package and Change requirements for a blocked preview", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        const {rerender} = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task(
            "task-p",
            "FAILED",
            refusedPreview(["unknown role x"], {missingTrustees: true})
        )
        rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-upload").textContent).toBe(
            "configurationPackage.hub.actions.importFixed"
        )
        expect(screen.getByTestId("package-change-requirements")).toBeTruthy()
        expect(applyButton().hidden).toBe(true)
        expect(applyButton().disabled).toBe(true)
        // The recorded reasons come before the section list, so a phone stacks them first.
        expect(
            screen
                .getByTestId("package-blocked")
                .compareDocumentPosition(screen.getByTestId("package-section-rows")) &
                Node.DOCUMENT_POSITION_FOLLOWING
        ).toBeTruthy()
        expect(
            screen
                .getByTestId("package-run-card")
                .compareDocumentPosition(screen.getByTestId("package-receipt")) &
                Node.DOCUMENT_POSITION_FOLLOWING
        ).toBeTruthy()
        const badge = (section: string) =>
            screen
                .getByTestId(`package-section-row-${section}`)
                .querySelector("[data-badge]")
                ?.getAttribute("data-badge")
        // Blocked and missing rows are folded into the ordered section rows.
        expect(badge("tenant-configuration")).toBe("blocked")
        expect(
            screen.getByTestId("package-section-row-tenant-configuration").textContent
        ).toContain("unknown role x")
        expect(badge("trustees")).toBe("missing")
        expect(
            Array.from(
                screen.getByTestId("package-run-stages").querySelectorAll("[data-state]")
            ).map((stage) => stage.getAttribute("data-state"))
        ).toEqual(["done", "blocked", "pending", "pending"])
        fireEvent.click(screen.getByTestId("package-change-requirements"))
        const picker = screen.getByTestId("package-requirements-picker")
        expect(
            within(screen.getByTestId("package-upload-drawer")).getByTestId(
                "package-requirements-picker"
            )
        ).toBe(picker)
        // The requirement boxes of the one options list (the import boxes and
        // the Projects choice share its rows).
        expect(
            Array.from(picker.querySelectorAll("input[type=checkbox]"))
                .map((box) => box.getAttribute("aria-label"))
                .filter((label) => !label?.startsWith("import ") && label !== "projects")
        ).toEqual([
            "tenant-configuration",
            "tenant-settings",
            "role-permissions",
            "admin-accounts",
            "trustees",
            "message-templates",
            "messaging-accounts",
            "election-event",
            "census",
        ])
        expect(mockApply).toHaveBeenCalledTimes(1)
    })

    it("keeps the tenant's applied receipt separate from the current run", async () => {
        mockHistory = [
            {
                id: "task-later-preview",
                created_at: "2026-11-26T09:41:00Z",
                execution_status: "SUCCESS",
                executed_by_user: "ops.lead",
                annotations: record("previewed"),
            },
            {
                id: "task-applied",
                created_at: "2026-11-24T14:02:00Z",
                execution_status: "SUCCESS",
                executed_by_user: "ops.lead",
                annotations: record("applied"),
            },
        ]
        await previewed()
        const receipt = screen.getByTestId("package-receipt")
        expect(receipt.textContent).toContain("task-applied")
        expect(receipt.textContent).toContain("2026-11-24T14:02:00Z")
        expect(receipt.textContent).not.toContain("task-p")
        expect(screen.getByTestId("package-run-card").textContent).toContain("task-p")
    })

    it("says no package is applied when the recent history holds none", () => {
        render(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-receipt").textContent).toContain(
            "configurationPackage.hub.receipt.none"
        )
    })

    it("previews the same followed document again, with the new requirements, once clicked", async () => {
        await previewed()
        showAdvanced()
        fireEvent.click(screen.getByRole("checkbox", {name: "census"}))
        expect(applyButton().disabled).toBe(true)
        // The disabled Apply points at the reason it is off.
        const reason = screen.getByTestId("package-stale-reason")
        expect(applyButton().getAttribute("aria-describedby")).toBe(reason.id)
        expect(reason.textContent).toBe("configurationPackage.hub.staleReason")
        mockApply.mockResolvedValueOnce(accepted("task-p2"))
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-preview-again"))
        })
        expect(mockApply.mock.calls.map(([options]) => options.variables)).toEqual([
            expect.objectContaining({documentId: "doc-1", mode: "preview"}),
            expect.objectContaining({
                documentId: "doc-1",
                mode: "preview",
                requirements: {...DEFAULT_REQUIREMENTS, census: "optional"},
            }),
        ])
        expect(mockManagedApply).not.toHaveBeenCalled()
    })

    it("offers no Preview again when the platform read other bytes than the entered SHA-256", async () => {
        mockSha = "f".repeat(64)
        await previewed()
        expect(screen.getByTestId("package-sha-mismatch")).toBeTruthy()
        expect(screen.queryByTestId("package-preview-again")).toBeNull()
        expect(screen.getAllByTestId("package-upload")).toHaveLength(1)
    })

    it("names the previewed package and the sections that change, in order, before Apply", async () => {
        await previewed()
        fireEvent.click(applyButton())
        const identity = screen.getByTestId("package-confirm-identity")
        expect(identity.textContent).toContain("abcdef0123456789abcdef")
        expect(
            Array.from(screen.getByTestId("package-confirm-order").querySelectorAll("li")).map(
                (item) => item.textContent
            )
        ).toEqual(["configurationPackage.sections.tenant-configuration"])
        expect(mockApply.mock.calls.map(([options]) => options.variables.mode)).toEqual(["preview"])
    })

    it("shows a selected run's recorded identity and section results in History", () => {
        const applied = record("applied")
        Object.assign(applied.application, {
            managedRosterBinding: {sha256: "ab".repeat(32), generation: 3, requiredApprovals: 2},
        })
        mockHistory = [
            {
                id: "task-refused",
                created_at: "2026-11-25T10:00:00Z",
                execution_status: "FAILED",
                executed_by_user: "ops.backup",
                annotations: refusedPreview(["unknown role x"]),
            },
            {
                id: "task-applied",
                created_at: "2026-11-24T14:02:00Z",
                execution_status: "SUCCESS",
                executed_by_user: "ops.lead",
                annotations: applied,
            },
        ]
        render(<SettingsConfigurationPackage />)
        fireEvent.click(screen.getByTestId("package-rail-history"))
        expect(screen.getByTestId("package-history-detail").textContent).toContain("refused")
        fireEvent.click(screen.getByTestId("package-history-row-task-applied"))
        const detail = screen.getByTestId("package-history-detail")
        expect(detail.textContent).toContain("ops.lead")
        expect(detail.textContent).toContain("task-applied")
        expect(detail.textContent).toContain('"generation":3')
        expect(detail.querySelector('[data-badge="applied"]')).toBeTruthy()
    })

    it("lists a messaging account change in the confirmation order, as in its proposed changes", async () => {
        const view = await previewed()
        finishPortablePreview(undefined, [
            {reference: "package:ses", action: "replace", channel: "EMAIL", provider: "AWS_SES"},
        ])
        const sections = mockTask.annotations.application.sections
        sections[sections.length - 1].status.preview.needsApply = false
        view.rerender(<SettingsConfigurationPackage />)
        await act(async () => fireEvent.click(applyButton()))
        const order = Array.from(
            screen.getByTestId("package-confirm-order").querySelectorAll("li")
        ).map((item) => item.textContent)
        expect(order).toEqual([
            "configurationPackage.sections.tenant-configuration",
            "configurationPackage.sections.messaging-accounts",
        ])
        const proposed = within(screen.getByTestId("package-proposed-changes"))
        expect(proposed.getByText("configurationPackage.sections.messaging-accounts")).toBeTruthy()
        expect(mockManagedApply).not.toHaveBeenCalled()
    })

    it("requires the operator to retain each reviewed provider before submitting Apply", async () => {
        const view = await previewed()
        finishPortablePreview(undefined, [
            {
                reference: "package:ses",
                action: "replace",
                channel: "EMAIL",
                provider: "AWS_SES",
                keep_provider: true,
            },
        ])
        view.rerender(<SettingsConfigurationPackage />)
        await act(async () => fireEvent.click(applyButton()))
        const confirm = screen.getByTestId("package-apply-confirm") as HTMLButtonElement
        expect(confirm.disabled).toBe(true)
        fireEvent.click(
            screen.getByRole("checkbox", {
                name: "messaging.providerChoice.keepCurrent · package:ses",
            })
        )
        expect(confirm.disabled).toBe(false)
        mockManagedApply.mockResolvedValue(accepted("task-a"))
        await act(async () => fireEvent.click(confirm))
        expect(mockManagedApply).toHaveBeenCalledWith(
            expect.objectContaining({
                variables: expect.objectContaining({
                    previewTaskId: "task-p",
                    keepMessagingProviders: ["package:ses"],
                }),
            })
        )
    })

    it("makes a blocked preview historical after Change requirements and previews the same import again", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        const {rerender} = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task(
            "task-p",
            "FAILED",
            refusedPreview(["unknown role x"], {missingTrustees: true})
        )
        rerender(<SettingsConfigurationPackage />)
        expect(screen.queryByTestId("package-blocked-historical")).toBeNull()
        fireEvent.click(screen.getByTestId("package-change-requirements"))
        // The drawer is modal: its own controls are reachable, the page behind it is not.
        const drawer = screen.getByTestId("package-upload-drawer")
        fireEvent.click(within(drawer).getByRole("checkbox", {name: "census"}))
        expect(
            within(drawer).getByRole("button", {
                name: "configurationPackage.hub.actions.previewAgainSame",
            })
        ).toBeTruthy()
        expect(
            screen.queryByRole("heading", {
                name: "configurationPackage.workflow.phases.previewAgain.title",
            })
        ).toBeNull()
        // Close it as a user would, keeping the changed requirements.
        fireEvent.keyDown(drawer, {key: "Escape"})
        await waitFor(() => expect(screen.queryByTestId("package-upload-drawer")).toBeNull())
        // What that run found stays visible, as that run's history.
        expect(screen.getByTestId("package-blocked").getAttribute("data-historical")).toBe("true")
        expect(screen.getByTestId("package-blocked").textContent).toContain("unknown role x")
        expect(screen.getByTestId("package-sections-historical")).toBeTruthy()
        expect(
            within(screen.getByTestId("package-workflow")).getByRole("heading", {
                name: "configurationPackage.workflow.phases.previewAgain.title",
            })
        ).toBeTruthy()
        // Fail closed: nothing to apply until a new Preview succeeds.
        expect(applyButton().disabled).toBe(true)
        mockApply.mockResolvedValueOnce(accepted("task-p2"))
        // Preview again from the page header: the same import, no new upload.
        await act(async () => {
            fireEvent.click(
                within(screen.getByTestId("package-workflow")).getByRole("button", {
                    name: "configurationPackage.hub.actions.previewAgain",
                })
            )
        })
        expect(screen.queryByTestId("package-upload-drawer")).toBeNull()
        expect(mockApply.mock.calls.map(([options]) => options.variables)).toEqual([
            expect.objectContaining({documentId: "doc-1", mode: "preview"}),
            expect.objectContaining({
                documentId: "doc-1",
                mode: "preview",
                requirements: {...DEFAULT_REQUIREMENTS, census: "optional"},
            }),
        ])
        expect(applyButton().disabled).toBe(true)
        // The new Preview's own refusal is current, not historical.
        mockTask = task("task-p2", "FAILED", refusedPreview(["unknown role x"]))
        rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-blocked").getAttribute("data-historical")).toBeNull()
        expect(mockManagedApply).not.toHaveBeenCalled()
    })

    it("previews the same import again from inside the requirements drawer", async () => {
        mockApply.mockResolvedValue(accepted("task-p"))
        const {rerender} = render(<SettingsConfigurationPackage />)
        await upload()
        mockTask = task(
            "task-p",
            "FAILED",
            refusedPreview(["unknown role x"], {missingTrustees: true})
        )
        rerender(<SettingsConfigurationPackage />)
        fireEvent.click(screen.getByTestId("package-change-requirements"))
        const drawer = screen.getByTestId("package-upload-drawer")
        // Not offered until the requirements differ from the refused run's.
        expect(
            within(drawer).queryByRole("button", {
                name: "configurationPackage.hub.actions.previewAgainSame",
            })
        ).toBeNull()
        fireEvent.click(within(drawer).getByRole("checkbox", {name: "census"}))
        mockApply.mockResolvedValueOnce(accepted("task-p2"))
        await act(async () => {
            fireEvent.click(
                within(drawer).getByRole("button", {
                    name: "configurationPackage.hub.actions.previewAgainSame",
                })
            )
        })
        await waitFor(() => expect(screen.queryByTestId("package-upload-drawer")).toBeNull())
        expect(mockApply.mock.calls.map(([options]) => options.variables)).toEqual([
            expect.objectContaining({documentId: "doc-1", mode: "preview"}),
            expect.objectContaining({
                documentId: "doc-1",
                mode: "preview",
                requirements: {...DEFAULT_REQUIREMENTS, census: "optional"},
            }),
        ])
        expect(applyButton().disabled).toBe(true)
        expect(mockManagedApply).not.toHaveBeenCalled()
    })

    it("routes a missing managed signer roster to Signing trust, keeping import disabled", () => {
        mockRoster = {...managedRoster, generation: "0", active_sha256: null}
        render(<SettingsConfigurationPackage />)
        expect((screen.getByTestId("package-upload") as HTMLButtonElement).disabled).toBe(true)
        expect(screen.queryByTestId("package-check-trust-again")).toBeNull()
        fireEvent.click(screen.getByTestId("package-open-trust"))
        expect(screen.getByTestId("package-trust-panel")).toBeTruthy()
        expect(screen.getByTestId("package-rail-trust").getAttribute("aria-current")).toBe("page")
        expect(mockApply).not.toHaveBeenCalled()
    })

    it("offers Check again when the trust check failed, re-reading only", async () => {
        mockRoster = null
        render(<SettingsConfigurationPackage />)
        expect((screen.getByTestId("package-upload") as HTMLButtonElement).disabled).toBe(true)
        expect(screen.queryByTestId("package-open-trust")).toBeNull()
        await act(async () => {
            fireEvent.click(screen.getByTestId("package-check-trust-again"))
        })
        expect(mockRosterRead).toHaveBeenCalledTimes(1)
        expect(mockApply).not.toHaveBeenCalled()
    })

    it("never shows complete for an applied record on a task that did not succeed", async () => {
        const {rerender} = await previewed()
        mockApply.mockResolvedValueOnce(accepted("task-a"))
        await apply()
        mockTask = task("task-a", "FAILED", record("applied"))
        rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-workflow").getAttribute("data-phase")).toBe("attention")
        expect(screen.getByTestId("package-outcome").textContent).toBe(
            "configurationPackage.hub.appliedNotConfirmed"
        )
        expect(
            screen
                .getByTestId("package-section-row-tenant-configuration")
                .querySelector("[data-badge]")
                ?.getAttribute("data-badge")
        ).toBe("notConfirmed")
        const detailsChip = screen.getByTestId("section-state-tenant-configuration")
        expect(detailsChip.className).not.toContain("MuiChip-colorSuccess")
        expect(detailsChip.textContent).toContain("configurationPackage.hub.badge.notConfirmed")
        // One line, whatever the column width.
        expect(
            window.getComputedStyle(detailsChip.querySelector(".MuiChip-label")!).whiteSpace
        ).toBe("nowrap")
        mockTask = task("task-a", "SUCCESS", record("applied"))
        rerender(<SettingsConfigurationPackage />)
        expect(screen.getByTestId("package-workflow").getAttribute("data-phase")).toBe("complete")
    })

    it("shows an applied record on a task that did not succeed as not confirmed in History", () => {
        mockHistory = [
            {
                id: "task-contradicted",
                created_at: "2026-11-25T10:00:00Z",
                execution_status: "FAILED",
                executed_by_user: "ops.backup",
                annotations: record("applied"),
            },
            {
                id: "task-confirmed",
                created_at: "2026-11-24T14:02:00Z",
                execution_status: "SUCCESS",
                executed_by_user: "ops.lead",
                annotations: record("applied"),
            },
        ]
        render(<SettingsConfigurationPackage />)
        // The receipt skips the contradicted run.
        expect(screen.getByTestId("package-receipt").textContent).toContain("task-confirmed")
        expect(screen.getByTestId("package-receipt").textContent).not.toContain("task-contradicted")
        fireEvent.click(screen.getByTestId("package-rail-history"))
        const chip = (id: string) =>
            screen.getByTestId(`package-history-row-${id}`).querySelector(".MuiChip-root")
        expect(chip("task-contradicted")?.textContent).toBe(
            "configurationPackage.hub.appliedNotConfirmed"
        )
        expect(chip("task-contradicted")?.className).not.toContain("MuiChip-colorSuccess")
        expect(chip("task-confirmed")?.textContent).toBe("applied")
        expect(chip("task-confirmed")?.className).toContain("MuiChip-colorSuccess")
        const detail = screen.getByTestId("package-history-detail")
        expect(detail.textContent).toContain("configurationPackage.hub.appliedNotConfirmed")
        expect(detail.querySelector('[data-badge="applied"]')).toBeNull()
        expect(detail.querySelector('[data-badge="notConfirmed"]')).toBeTruthy()
        fireEvent.click(screen.getByTestId("package-history-row-task-confirmed"))
        expect(
            screen.getByTestId("package-history-detail").querySelector('[data-badge="applied"]')
        ).toBeTruthy()
    })

    it("labels the receipt's task time as when the run started", () => {
        mockHistory = [
            {
                id: "task-applied",
                created_at: "2026-11-24T14:02:00Z",
                execution_status: "SUCCESS",
                executed_by_user: "ops.lead",
                annotations: record("applied"),
            },
        ]
        render(<SettingsConfigurationPackage />)
        const receipt = screen.getByTestId("package-receipt").textContent
        expect(receipt).toContain("configurationPackage.hub.historyStarted")
        expect(receipt).not.toContain("configurationPackage.hub.receipt.applied")
    })

    it("brings a run started from another tab, and its error, forward on Overview", async () => {
        mockApply.mockResolvedValueOnce(accepted("task-p"))
        render(<SettingsConfigurationPackage />)
        fireEvent.click(screen.getByTestId("package-rail-history"))
        await upload()
        expect(screen.getByTestId("package-rail-overview").getAttribute("aria-current")).toBe(
            "page"
        )
        expect(screen.getByTestId("package-run")).toBeTruthy()

        fireEvent.click(screen.getByTestId("package-stop-following"))
        fireEvent.click(screen.getByTestId("package-rail-trustees"))
        mockApply.mockRejectedValueOnce(new Error("network down"))
        await upload()
        expect(screen.getByTestId("package-rail-overview").getAttribute("aria-current")).toBe(
            "page"
        )
        expect(screen.getByTestId("package-error").textContent).toContain("network down")
    })

    it("shows signing trust as a neutral outlined tile, not a filled themed button", () => {
        render(
            <ThemeProvider theme={adminTheme}>
                <SettingsConfigurationPackage />
            </ThemeProvider>
        )
        const tile = screen.getByTestId("package-trust-summary")
        expect(tile.tagName).toBe("BUTTON")
        expect(tile.className).not.toContain("MuiButton-")
        // The same surface as the header it sits in.
        expect(window.getComputedStyle(tile).backgroundColor).toBe(
            window.getComputedStyle(screen.getByTestId("package-workflow")).backgroundColor
        )
        fireEvent.click(tile)
        expect(screen.getByTestId("package-trust-panel")).toBeTruthy()
    })

    describe("continuing a stopped signed import", () => {
        const stoppedRow = (annotations: unknown, id = "task-a") => ({
            id,
            created_at: "2026-11-26T09:44:00Z",
            execution_status: "FAILED",
            executed_by_user: "operator-a",
            annotations,
        })
        const completedRow = {
            id: "task-r14",
            created_at: "2026-11-24T14:02:00Z",
            execution_status: "SUCCESS",
            executed_by_user: "ops.lead",
            annotations: record("applied"),
        }
        const badgeOf = (section: string) =>
            screen
                .getByTestId(`package-section-row-${section}`)
                .querySelector("[data-badge]")
                ?.getAttribute("data-badge")

        it("previews only what is left of the same import, then applies it after confirmation", async () => {
            mockApply.mockResolvedValueOnce(accepted("task-p"))
            const view = render(<SettingsConfigurationPackage />)
            // The default leaves Trustees optional; Messaging accounts made required.
            showAdvanced()
            fireEvent.click(screen.getByRole("checkbox", {name: "messaging-accounts"}))
            await upload()
            const first = record("previewed")
            first.application.packageSha256 = ORIGINAL_SHA
            mockTask = task("task-p", "SUCCESS", first)
            view.rerender(<SettingsConfigurationPackage />)
            mockApply.mockResolvedValueOnce(accepted("task-a"))
            await apply()
            // The event failed (its default S3 template was missing); the record keeps no
            // requirements for this legacy delivery, so they come from this browser's run.
            const stopped = partialApply({requirements: null})
            mockTask = task("task-a", "FAILED", stopped)
            mockHistory = [stoppedRow(stopped), completedRow]
            view.rerender(<SettingsConfigurationPackage />)

            expect(screen.getByTestId("package-recovery").textContent).toContain(
                "configurationPackage.sections.election-event"
            )
            expect(badgeOf("tenant-configuration")).toBe("applied")
            expect(badgeOf("election-event")).toBe("failed")
            // The completed receipt stays; the partial update is said, not claimed.
            expect(screen.getByTestId("package-receipt").textContent).toContain("task-r14")
            expect(screen.getByTestId("package-receipt-partial").textContent).toContain("task-a")

            // The template is repaired outside; continue the same import.
            mockApply.mockResolvedValueOnce(accepted("task-r"))
            const remaining = screen.getByTestId("package-preview-remaining")
            await act(async () => {
                fireEvent.click(remaining)
                // A second click while the first is in flight submits nothing more.
                fireEvent.click(remaining)
            })
            expect(mockApply).toHaveBeenCalledTimes(3)
            // The stopped run recorded no selection (it imported everything carried),
            // so its continuation selects everything explicitly, Trustees included.
            expect(mockApply.mock.calls[2][0].variables).toEqual({
                tenantId: "t1",
                documentId: "doc-1",
                mode: "preview",
                requirements: ORIGINAL_REQUIREMENTS,
                projects: "import",
                importSections: ALL_IMPORT_NAMES,
            })
            // The signed subset is preserved in the actual Preview request above.
            // Nothing to apply until that new Preview succeeds.
            expect(applyButton().disabled).toBe(true)

            // The saved Preview exists, but its task did not finish successfully.
            // It cannot be applied and the existing same-document retry is offered.
            mockTask = task("task-r", "FAILED", remainingPreview())
            view.rerender(<SettingsConfigurationPackage />)
            expect(applyButton().disabled).toBe(true)
            mockApply.mockResolvedValueOnce(accepted("task-r2"))
            await act(async () => {
                fireEvent.click(screen.getByTestId("package-preview-again"))
            })
            expect(mockApply.mock.calls[3][0].variables).toEqual({
                tenantId: "t1",
                documentId: "doc-1",
                mode: "preview",
                requirements: ORIGINAL_REQUIREMENTS,
                projects: "import",
                importSections: ALL_IMPORT_NAMES,
            })
            mockTask = task("task-r2", "SUCCESS", remainingPreview())
            view.rerender(<SettingsConfigurationPackage />)
            expect(screen.queryByTestId("package-preview-remaining")).toBeNull()
            expect(applyButton().disabled).toBe(false)
            fireEvent.click(applyButton())
            expect(
                Array.from(screen.getByTestId("package-confirm-order").querySelectorAll("li")).map(
                    (item) => item.textContent
                )
            ).toEqual(["configurationPackage.sections.election-event"])
            expect(screen.getByTestId("package-confirm-recovery")).toBeTruthy()
            expect(mockApply).toHaveBeenCalledTimes(4)
            mockApply.mockResolvedValueOnce(accepted("task-a2"))
            await act(async () => {
                fireEvent.click(screen.getByTestId("package-apply-confirm"))
            })
            // Importing Projects always names the operator's exact Preview,
            // even without a managed roster or portable messaging.
            expect(mockApply.mock.calls[4][0].variables).toEqual({
                tenantId: "t1",
                documentId: "doc-1",
                mode: "apply",
                requirements: ORIGINAL_REQUIREMENTS,
                projects: "import",
                importSections: ALL_IMPORT_NAMES,
                // Projects and the explicit selection both bind this
                // operator's own Preview.
                previewTaskId: "task-r2",
            })
            expect(mockManagedApply).not.toHaveBeenCalled()
        })

        it("cancels recovery without changing or locking the existing requirements", () => {
            mockHistory = [stoppedRow(partialApply()), completedRow]
            render(<SettingsConfigurationPackage />)
            showAdvanced()
            const trustees = screen.getByRole("checkbox", {name: "trustees"}) as HTMLInputElement
            expect(trustees.checked).toBe(false)
            fireEvent.click(screen.getByTestId("package-preview-remaining"))
            expect(screen.getByTestId("package-recovery-identity")).toBeTruthy()
            fireEvent.click(screen.getByTestId("drawer-cancel"))
            expect(screen.queryByTestId("package-recovery-identity")).toBeNull()
            expect(trustees.checked).toBe(false)
            expect(trustees.disabled).toBe(false)
            expect(mockApply).not.toHaveBeenCalled()
        })

        it("asks for the same file elsewhere and refuses any other package", async () => {
            mockHistory = [stoppedRow(partialApply()), completedRow]
            render(<SettingsConfigurationPackage />)
            fireEvent.click(screen.getByTestId("package-preview-remaining"))
            const identity = screen.getByTestId("package-recovery-identity")
            expect(identity.textContent).toContain(ORIGINAL_SHA)
            expect(screen.queryByTestId("package-requirements-picker")).toBeNull()

            // An entered SHA-256 of another package.
            mockSha = "d1".repeat(32)
            await act(async () => {
                fireEvent.click(screen.getByTestId("drawer-upload"))
            })
            expect(screen.getByTestId("package-error").textContent).toBe(
                "configurationPackage.hub.recovery.wrongFile"
            )
            // An encrypted delivery whose authenticated bytes are another package.
            mockSha = ""
            mockEncryptedSha = "e2".repeat(32)
            fireEvent.click(screen.getByTestId("package-preview-remaining"))
            await act(async () => {
                fireEvent.click(screen.getByTestId("drawer-upload"))
            })
            expect(screen.getByTestId("package-error").textContent).toBe(
                "configurationPackage.hub.recovery.wrongFile"
            )
            expect(mockApply).not.toHaveBeenCalled()

            // The same package: a Preview with the original requirements.
            mockEncryptedSha = ORIGINAL_SHA
            mockApply.mockResolvedValueOnce(accepted("task-r"))
            fireEvent.click(screen.getByTestId("package-preview-remaining"))
            await act(async () => {
                fireEvent.click(screen.getByTestId("drawer-upload"))
            })
            expect(mockApply.mock.calls.map(([options]) => options.variables)).toEqual([
                {
                    tenantId: "t1",
                    documentId: "doc-1",
                    mode: "preview",
                    requirements: ORIGINAL_REQUIREMENTS,
                    projects: "import",
                    importSections: ALL_IMPORT_NAMES,
                    encryptedPayloadSha256: ORIGINAL_SHA,
                },
            ])
        })

        it("never applies a continuation that read other bytes", async () => {
            mockHistory = [stoppedRow(partialApply())]
            const view = render(<SettingsConfigurationPackage />)
            fireEvent.click(screen.getByTestId("package-preview-remaining"))
            mockApply.mockResolvedValueOnce(accepted("task-r"))
            await act(async () => {
                fireEvent.click(screen.getByTestId("drawer-upload"))
            })
            mockTask = task("task-r", "SUCCESS", remainingPreview("f3".repeat(32)))
            view.rerender(<SettingsConfigurationPackage />)
            expect(screen.getByTestId("package-sha-mismatch")).toBeTruthy()
            expect(applyButton().disabled).toBe(true)
            expect(mockApply).toHaveBeenCalledTimes(1)
        })

        it.each([
            ["an unsettled submission", partialApply({inFlight: "task-s7"}), "unsettled"],
            ["an unknown outcome", partialApply({outcome: "unknown"}), "unsettled"],
            [
                "a roster binding the receiver no longer enforces",
                partialApply({
                    rosterBinding: {sha256: "ab".repeat(32), generation: 1, requiredApprovals: 2},
                }),
                "rosterChanged",
            ],
        ])("waits or fails closed on %s", (_, annotations, reason) => {
            mockHistory = [stoppedRow(annotations)]
            render(<SettingsConfigurationPackage />)
            expect(screen.queryByTestId("package-preview-remaining")).toBeNull()
            expect(screen.getByTestId("package-recovery-blocked").textContent).toBe(
                `configurationPackage.hub.recovery.blocked.${reason}`
            )
            fireEvent.click(screen.getByTestId("package-rail-history"))
            expect(screen.queryByTestId("package-history-continue")).toBeNull()
            expect(screen.getByTestId("package-history-recovery-blocked")).toBeTruthy()
            expect(mockApply).not.toHaveBeenCalled()
        })

        it("offers Continue this import only on the latest stopped Apply", () => {
            mockHistory = [stoppedRow(partialApply()), completedRow]
            const view = render(<SettingsConfigurationPackage />)
            fireEvent.click(screen.getByTestId("package-rail-history"))
            fireEvent.click(screen.getByTestId("package-history-row-task-r14"))
            expect(screen.queryByTestId("package-history-continue")).toBeNull()
            fireEvent.click(screen.getByTestId("package-history-row-task-a"))
            fireEvent.click(screen.getByTestId("package-history-continue"))
            expect(screen.getByTestId("package-recovery-identity")).toBeTruthy()
            view.unmount()

            // A newer Preview has no effect on the previously recorded Apply.
            mockHistory = [
                {...completedRow, id: "task-newer", annotations: record("previewed")},
                stoppedRow(partialApply()),
                completedRow,
            ]
            render(<SettingsConfigurationPackage />)
            expect(screen.getByTestId("package-preview-remaining")).toBeTruthy()
            expect(screen.getByTestId("package-receipt-partial").textContent).toContain("task-a")
            fireEvent.click(screen.getByTestId("package-rail-history"))
            fireEvent.click(screen.getByTestId("package-history-row-task-a"))
            expect(screen.getByTestId("package-history-continue")).toBeTruthy()
        })
    })
})
