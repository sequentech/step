/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import {
    blockingRefusals,
    PENDING_RESET_KEY,
    PENDING_RESET_MAX_AGE_MS,
    PENDING_RESET_PARAM,
    PREVIEW_REFRESH_MS,
    readPendingReset,
    TenantResetCard,
    type TenantResetPreview,
} from "./TenantResetCard"

const TENANT = "11111111-1111-4111-8111-111111111111"
const mockReset = jest.fn()
const mockLoad = jest.fn()
const mockRefetch = jest.fn()
const mockRefetchTask = jest.fn()
const mockReauthWithGold = jest.fn()
let mockAuthorized = true
let mockGold = true
const ADMIN = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
// "" until the profile loads.
let mockUserId = ADMIN
let mockPreview: TenantResetPreview
type Task = {id: string; execution_status: string; annotations: unknown; logs: unknown}
// null: nothing read yet; []: the task can't be found.
let mockTasks: Task[] | null
let mockPreviewError: Error | undefined
let mockLoading = false

const preview = (over: Partial<TenantResetPreview> = {}): TenantResetPreview => ({
    enabled: true,
    has_baseline: true,
    baseline_captured_at: "2026-11-28 09:00:00+00",
    resetting: false,
    election_events: [{id: "e1", name: "General election"}],
    rows: {election_event: 1, election: 2},
    cast_ballots: 0,
    sealed_ballots: 0,
    refusals: [],
    erase_ballots_phrase: "ERASE BALLOTS",
    confirmation_phrase: "RESET",
    ...over,
})

jest.mock("@apollo/client", () => ({
    gql: jest.fn(),
    useLazyQuery: () => [
        mockLoad,
        {
            data: mockPreviewError ? undefined : {tenant_reset_preview: mockPreview},
            error: mockPreviewError,
            loading: mockLoading,
            refetch: mockRefetch,
        },
    ],
    useMutation: () => [mockReset],
    // As Apollo does, a skipped query gives no data.
    useQuery: (_query: unknown, options?: {skip?: boolean}) => ({
        data:
            mockTasks && !options?.skip ? {sequent_backend_tasks_execution: mockTasks} : undefined,
        loading: false,
        refetch: mockRefetchTask,
    }),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, values?: Record<string, unknown>) =>
            values ? `${key} ${JSON.stringify(values)}` : key,
        i18n: {language: "en"},
    }),
}))
// The names come from the sidebar tree's renderer, which reads records
// through ui-core and react-admin; this Jest setup loads neither.
jest.mock("@sequentech/ui-core", () =>
    jest.requireActual("../../../../ui-core/src/services/translate")
)
jest.mock("react-admin", () => ({useGetOne: () => ({data: undefined})}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isAuthorized: () => mockAuthorized,
        isGoldUser: () => mockGold,
        get userId() {
            return mockUserId
        },
        reauthWithGold: (url: string, forceFresh?: boolean) => mockReauthWithGold(url, forceFresh),
    }),
}))

beforeEach(() => {
    jest.clearAllMocks()
    mockAuthorized = true
    mockGold = true
    mockUserId = ADMIN
    window.sessionStorage.clear()
    window.history.replaceState(null, "", "/")
    mockReauthWithGold.mockResolvedValue(undefined)
    mockPreview = preview()
    mockTasks = null
    mockPreviewError = undefined
    mockLoading = false
    mockLoad.mockResolvedValue({})
    mockRefetch.mockResolvedValue({})
    mockRefetchTask.mockResolvedValue({})
    mockReset.mockResolvedValue({data: {reset_tenant: {task_execution: {id: "task-1"}}}})
})
afterEach(cleanup)

const openDialog = () => {
    render(<TenantResetCard tenantId={TENANT} />)
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.open"}))
}
const confirmButton = () => screen.getByTestId("tenant-reset-confirm")
const type = (testId: string, value: string) =>
    fireEvent.change(screen.getByTestId(testId), {target: {value}})

test("is hidden without the reset permission", () => {
    mockAuthorized = false
    render(<TenantResetCard tenantId={TENANT} />)
    expect(screen.queryByTestId("tenant-reset-card")).not.toBeInTheDocument()
})

test("resets only after RESET is typed, not the tenant's identifier", async () => {
    openDialog()
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-confirmation", "acme")
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-confirmation", "reset")
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-confirmation", " RESET ")
    expect(confirmButton()).toBeEnabled()
    fireEvent.click(confirmButton())
    await waitFor(() =>
        expect(mockReset).toHaveBeenCalledWith({
            variables: {
                tenant_id: TENANT,
                confirmation: "RESET",
                erase_ballots_confirmation: null,
                delete_tenant_ids: [],
                delete_tenants_confirmation: [],
            },
        })
    )
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
})

test("Cancel is the white button and the reset button the red one", () => {
    openDialog()
    expect(screen.getByRole("button", {name: "configurationPackage.reset.cancel"})).toHaveClass(
        "MuiButton-secondary"
    )
    expect(confirmButton()).toHaveClass("MuiButton-solidWarning")
})

test("a tenant with no pre-import state says it goes back to a new tenant and can be reset", () => {
    mockPreview = preview({has_baseline: false, baseline_captured_at: null})
    openDialog()
    expect(screen.getByTestId("tenant-reset-no-baseline")).toHaveTextContent(
        "configurationPackage.reset.noBaseline"
    )
    expect(screen.getByText("configurationPackage.reset.keepsNewTenant")).toBeInTheDocument()
    expect(screen.queryByText("configurationPackage.reset.keeps")).not.toBeInTheDocument()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeEnabled()
})

test("a tenant that imported nothing yet gets no note about its pre-import state", () => {
    mockPreview = preview({
        has_baseline: false,
        baseline_captured_at: null,
        refusals: [{kind: "nothing_to_reset"}],
    })
    render(<TenantResetCard tenantId={TENANT} />)
    expect(screen.queryByTestId("tenant-reset-no-baseline")).not.toBeInTheDocument()
})

test("shows what the server refused and keeps the reset off", () => {
    mockPreview = preview({refusals: [{kind: "voting_open", election_event_id: "e1"}]})
    openDialog()
    expect(screen.getByTestId("tenant-reset-refusals")).toHaveTextContent(
        "configurationPackage.reset.refusal.voting_open"
    )
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeDisabled()
})

/** An election event or election as a refusal names it. */
const named = (id: string, i18n: Record<string, Record<string, string>>, labels?: object) => ({
    id,
    presentation: {i18n},
    ...(labels ? {labels} : {}),
})

test("names only the election events and elections that stop the reset, as the sidebar does", () => {
    mockPreview = preview({
        election_events: [
            {id: "e1", name: "General election"},
            {id: "e2", name: "By-election"},
            {id: "e3", name: "Unrelated event"},
        ],
        rows: {election_event: 3},
        refusals: [
            {
                kind: "voting_open",
                election_event_id: "e1",
                election_event: named("e1", {en: {name: "General election", alias: "GE 2026"}}),
                elections: [named("m1", {en: {name: "Mayor"}})],
            },
            {
                kind: "ballots",
                cast: 5,
                sealed: 2,
                overridable: false,
                elections: [
                    {
                        election_event: named(
                            "e2",
                            {en: {name: "By-election"}},
                            {display_name_suffix: "ERT"}
                        ),
                        election: named("c1", {en: {name: "Council", alias: "City council"}}),
                        cast: 3,
                        sealed: 2,
                    },
                ],
            },
        ],
    })
    openDialog()
    const refusals = screen.getByTestId("tenant-reset-refusals")
    // The alias when there is one, and an event's suffix, as in the sidebar.
    expect(refusals).toHaveTextContent("GE 2026")
    expect(refusals).toHaveTextContent("Mayor")
    expect(refusals).toHaveTextContent("By-election ERT")
    expect(refusals).toHaveTextContent("City council")
    expect(refusals).toHaveTextContent('"cast":3,"sealed":2')
    // Two of the five ballots are in events deleted earlier.
    expect(refusals).toHaveTextContent("configurationPackage.reset.ballotsInDeletedEvents")
    expect(refusals).toHaveTextContent('"cast":2')
    const dialog = screen.getByRole("dialog")
    expect(dialog).not.toHaveTextContent("General election")
    expect(dialog).not.toHaveTextContent("Unrelated event")
})

test("a refusal from a server that sends no names still names its event", () => {
    mockPreview = preview({refusals: [{kind: "locked_down", election_event_id: "e1"}]})
    openDialog()
    expect(screen.getByTestId("tenant-reset-refusals")).toHaveTextContent("General election")
})

test("while the dialog waits for the admin, the preview is read again, so new seals show", () => {
    jest.useFakeTimers()
    try {
        openDialog()
        mockRefetch.mockClear()
        act(() => {
            jest.advanceTimersByTime(PREVIEW_REFRESH_MS)
        })
        expect(mockRefetch).toHaveBeenCalledWith({tenant_id: TENANT})
        fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.cancel"}))
        mockRefetch.mockClear()
        act(() => {
            jest.advanceTimersByTime(PREVIEW_REFRESH_MS * 2)
        })
        expect(mockRefetch).not.toHaveBeenCalled()
    } finally {
        jest.useRealTimers()
    }
})

const pending = () => JSON.parse(window.sessionStorage.getItem(PENDING_RESET_KEY) ?? "null")
let returns = 0
/** Saves a confirmed reset waiting for Gold; `returned` makes this page the
 * return from its Gold sign-in. Each gets its own code, as each Gold return
 * does: the page's memory keeps a reset by its code. */
const savePending = (over: Record<string, unknown> = {}, returned = true) => {
    const nonce = typeof over.nonce === "string" ? over.nonce : `n0nce-${++returns}`
    window.sessionStorage.setItem(
        PENDING_RESET_KEY,
        JSON.stringify({
            tenantId: TENANT,
            confirmation: "RESET",
            phrase: "",
            deleteTenants: [],
            typedTenants: {},
            userId: ADMIN,
            savedAt: Date.now(),
            ...over,
            nonce,
        })
    )
    if (returned) {
        window.history.replaceState(
            null,
            "",
            `/?tabId=configuration-package&${PENDING_RESET_PARAM}=${nonce}`
        )
    }
}

test("without fresh Gold, a confirmed reset waits while the admin verifies with Gold", async () => {
    mockGold = false
    openDialog()
    expect(screen.getByTestId("tenant-reset-gold")).toHaveTextContent(
        "configurationPackage.reset.gold"
    )
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toHaveTextContent("configurationPackage.reset.confirmWithGold")
    fireEvent.click(confirmButton())
    await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
    const [url, forceFresh] = mockReauthWithGold.mock.calls[0]
    expect(forceFresh).toBe(true)
    expect(new URL(url).searchParams.get("tabId")).toBe("configuration-package")
    expect(pending()).toMatchObject({
        tenantId: TENANT,
        confirmation: "RESET",
        phrase: "",
        userId: ADMIN,
    })
    // The return URL carries the reset's own code.
    expect(new URL(url).searchParams.get(PENDING_RESET_PARAM)).toBe(pending().nonce)
    expect(mockReset).not.toHaveBeenCalled()
})

test("back from Gold, the confirmed reset is sent once and not kept", async () => {
    savePending({phrase: "ERASE BALLOTS"})
    mockPreview = preview({refusals: [{kind: "ballots", cast: 3, sealed: 0, overridable: true}]})
    render(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() =>
        expect(mockReset).toHaveBeenCalledWith({
            variables: {
                tenant_id: TENANT,
                confirmation: "RESET",
                erase_ballots_confirmation: "ERASE BALLOTS",
                delete_tenant_ids: [],
                delete_tenants_confirmation: [],
            },
        })
    )
    expect(mockReset).toHaveBeenCalledTimes(1)
    expect(window.sessionStorage.getItem(PENDING_RESET_KEY)).toBeNull()
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
})

test("back without Gold, nothing is sent and the dialog says so", async () => {
    mockGold = false
    savePending()
    const first = render(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-gold-incomplete")).toBeInTheDocument()
    expect(mockReset).not.toHaveBeenCalled()
    expect(window.sessionStorage.getItem(PENDING_RESET_KEY)).toBeNull()
    // Built again, the card still says so, with what was typed.
    first.unmount()
    render(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-gold-incomplete")).toBeInTheDocument()
    expect(screen.getByTestId("tenant-reset-confirmation")).toHaveValue("RESET")
    expect(mockReset).not.toHaveBeenCalled()
})

test("back from Gold, a reset the server now refuses is not sent", async () => {
    savePending()
    mockPreview = preview({refusals: [{kind: "voting_open", election_event_id: "e1"}]})
    render(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-refusals")).toBeInTheDocument()
    expect(mockReset).not.toHaveBeenCalled()
})

const TASK = {data: {reset_tenant: {task_execution: {id: "task-1"}}}}
const succeeded: Task[] = [{id: "task-1", execution_status: "SUCCESS", annotations: {}, logs: []}]
const returnCode = () => new URL(window.location.href).searchParams.get(PENDING_RESET_PARAM)

test("back from Gold, a card built again before the preview loads still sends the reset, once", async () => {
    savePending()
    mockLoading = true
    // The Settings tab is built again while the preview loads.
    render(<TenantResetCard tenantId={TENANT} />).unmount()
    mockLoading = false
    render(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() => expect(mockReset).toHaveBeenCalledTimes(1))
    expect(mockReset).toHaveBeenCalledWith({
        variables: {
            tenant_id: TENANT,
            confirmation: "RESET",
            erase_ballots_confirmation: null,
            delete_tenant_ids: [],
            delete_tenants_confirmation: [],
        },
    })
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
    expect(mockReauthWithGold).not.toHaveBeenCalled()
})

test("a card built again while the reset is sent follows it, and sends nothing more", async () => {
    savePending()
    let answer: (value: typeof TASK) => void = () => undefined
    mockReset.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
    const first = render(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() => expect(mockReset).toHaveBeenCalledTimes(1))
    first.unmount()
    const {rerender} = render(<TenantResetCard tenantId={TENANT} />)
    expect(screen.getByText("configurationPackage.reset.running")).toBeInTheDocument()
    await act(async () => answer(TASK))
    mockTasks = succeeded
    rerender(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-succeeded")).toBeInTheDocument()
    expect(mockReset).toHaveBeenCalledTimes(1)
    // Over: the address no longer carries the return, and nothing resumes.
    expect(returnCode()).toBeNull()
})

test("a card built again while the reset runs shows its task", async () => {
    savePending()
    const first = render(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
    first.unmount()
    const onReset = jest.fn()
    const {rerender} = render(<TenantResetCard tenantId={TENANT} onReset={onReset} />)
    expect(screen.getByText("configurationPackage.reset.running")).toBeInTheDocument()
    mockTasks = succeeded
    rerender(<TenantResetCard tenantId={TENANT} onReset={onReset} />)
    expect(await screen.findByTestId("tenant-reset-succeeded")).toBeInTheDocument()
    expect(onReset).toHaveBeenCalledTimes(1)
    expect(mockReset).toHaveBeenCalledTimes(1)
})

test("in StrictMode, as the portal runs in development, a card built again sends nothing more", async () => {
    savePending()
    const strict = () => (
        <React.StrictMode>
            <TenantResetCard tenantId={TENANT} />
        </React.StrictMode>
    )
    const first = render(strict())
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
    first.unmount()
    render(strict())
    await act(async () => undefined)
    expect(screen.getByText("configurationPackage.reset.running")).toBeInTheDocument()
    expect(mockReset).toHaveBeenCalledTimes(1)
})

test("cancelling once the reset waits for Gold drops it, even if the redirect goes on", async () => {
    mockGold = false
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    fireEvent.click(confirmButton())
    await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
    expect(pending()).not.toBeNull()
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.cancel"}))
    expect(pending()).toBeNull()
})

test("back from Gold as another admin, the reset is dropped unsent and unshown", async () => {
    savePending({userId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"})
    render(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
    expect(mockReset).not.toHaveBeenCalled()
    expect(new URL(window.location.href).searchParams.has(PENDING_RESET_PARAM)).toBe(false)
    // Opened again, nothing of the other admin's reset is there.
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.open"}))
    expect(screen.getByTestId("tenant-reset-confirmation")).toHaveValue("")
})

test("a reset can't go to verify with Gold before the admin's profile is known", () => {
    mockGold = false
    mockUserId = ""
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeDisabled()
    // One saved without an admin is never resumed.
    savePending({userId: ""})
    expect(readPendingReset(TENANT)).toBeNull()
})

test("back from Gold, the reset waits for the admin's profile before it is sent", async () => {
    mockUserId = ""
    savePending()
    const {rerender} = render(<TenantResetCard tenantId={TENANT} />)
    await act(async () => undefined)
    expect(mockReset).not.toHaveBeenCalled()
    mockUserId = ADMIN
    rerender(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() => expect(mockReset).toHaveBeenCalledTimes(1))
})

test("cancelling while the preview reloads after Gold sends nothing", async () => {
    savePending()
    mockLoading = true
    const {rerender} = render(<TenantResetCard tenantId={TENANT} />)
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.cancel"}))
    mockLoading = false
    rerender(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() => expect(mockLoad).toHaveBeenCalled())
    expect(mockReset).not.toHaveBeenCalled()
})

test("a waiting reset of another tenant is dropped, not kept for later", () => {
    savePending({tenantId: "22222222-2222-4222-8222-222222222222"})
    render(<TenantResetCard tenantId={TENANT} />)
    expect(window.sessionStorage.getItem(PENDING_RESET_KEY)).toBeNull()
    expect(mockReset).not.toHaveBeenCalled()
})

test("a reset whose Gold sign-in was abandoned is not sent by a later Gold sign-in", () => {
    // Fresh Gold from something else, and the page reached without the code.
    savePending({}, false)
    render(<TenantResetCard tenantId={TENANT} />)
    expect(mockReset).not.toHaveBeenCalled()
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
    // Another code in the address is not this reset's either.
    window.history.replaceState(null, "", `/?${PENDING_RESET_PARAM}=other`)
    expect(readPendingReset(TENANT)).toBeNull()
})

test("a waiting reset of another tenant, or an old one, is never sent", () => {
    const now = Date.now()
    savePending({tenantId: "22222222-2222-4222-8222-222222222222", savedAt: now})
    expect(readPendingReset(TENANT, now)).toBeNull()
    savePending({savedAt: now - PENDING_RESET_MAX_AGE_MS - 1})
    expect(readPendingReset(TENANT, now)).toBeNull()
    savePending({savedAt: now + 1})
    expect(readPendingReset(TENANT, now)).toBeNull()
    savePending({savedAt: now, nonce: ""})
    expect(readPendingReset(TENANT, now)).toBeNull()
    window.sessionStorage.setItem(PENDING_RESET_KEY, "{not json")
    expect(readPendingReset(TENANT, now)).toBeNull()
    savePending({savedAt: now})
    expect(readPendingReset(TENANT, now)).toMatchObject({confirmation: "RESET"})
    render(<TenantResetCard tenantId="22222222-2222-4222-8222-222222222222" />)
    expect(mockReset).not.toHaveBeenCalled()
})

test("with fresh Gold, the reset is sent without signing in again", async () => {
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toHaveTextContent(/^configurationPackage\.reset\.confirm$/)
    fireEvent.click(confirmButton())
    await waitFor(() => expect(mockReset).toHaveBeenCalledTimes(1))
    expect(mockReauthWithGold).not.toHaveBeenCalled()
})

test("erases ballots only where allowed and after the phrase", async () => {
    mockPreview = preview({
        cast_ballots: 3,
        refusals: [{kind: "ballots", cast: 3, sealed: 0, overridable: true}],
    })
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-phrase", "ERASE BALLOTS")
    expect(confirmButton()).toBeEnabled()
    fireEvent.click(confirmButton())
    await waitFor(() =>
        expect(mockReset).toHaveBeenCalledWith({
            variables: {
                tenant_id: TENANT,
                confirmation: "RESET",
                erase_ballots_confirmation: "ERASE BALLOTS",
                delete_tenant_ids: [],
                delete_tenants_confirmation: [],
            },
        })
    )
})

test("offers to finish a reset that did not finish", () => {
    mockPreview = preview({resetting: true})
    render(<TenantResetCard tenantId={TENANT} />)
    expect(screen.getByTestId("tenant-reset-unfinished")).toBeInTheDocument()
    expect(
        screen.getByRole("button", {name: "configurationPackage.reset.finish"})
    ).toBeInTheDocument()
})

test("a ballot refusal the deployment does not allow stays", () => {
    const fixed = {kind: "ballots" as const, cast: 1, sealed: 0, overridable: false}
    const allowed = {...fixed, overridable: true}
    expect(blockingRefusals([fixed], true)).toEqual([fixed])
    expect(blockingRefusals([allowed], true)).toEqual([])
    expect(blockingRefusals([allowed], false)).toEqual([allowed])
})

const startReset = async (onReset?: () => void) => {
    const view = render(<TenantResetCard tenantId={TENANT} onReset={onReset} />)
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.open"}))
    type("tenant-reset-confirmation", "RESET")
    fireEvent.click(confirmButton())
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
    return view
}

test("tells the page once the reset succeeded", async () => {
    const onReset = jest.fn()
    const {rerender} = await startReset(onReset)
    mockTasks = [{id: "task-1", execution_status: "SUCCESS", annotations: {}, logs: []}]
    rerender(<TenantResetCard tenantId={TENANT} onReset={onReset} />)
    expect(await screen.findByTestId("tenant-reset-succeeded")).toBeInTheDocument()
    expect(onReset).toHaveBeenCalledTimes(1)
})

const CALLER_REFUSED =
    "Your account would lose roles its groups give it now (publish-election-write, sign-generate-vvpat): have an admin who keeps those roles reset the tenant"
const failedTask = (reason: string, annotations: unknown = {}): Task[] => [
    {
        id: "task-1",
        execution_status: "FAILED",
        annotations,
        logs: [
            {created_date: "2026-12-06T04:00:00Z", log_text: "Reset started"},
            {
                created_date: "2026-12-06T04:00:01Z",
                log_text: `Error: Error resetting the tenant: ${reason}`,
            },
        ],
    },
]

test("a reset refused before its claim shows why, and that nothing changed", async () => {
    const {rerender} = await startReset()
    mockTasks = failedTask(CALLER_REFUSED)
    rerender(<TenantResetCard tenantId={TENANT} />)
    const failed = await screen.findByTestId("tenant-reset-failed")
    expect(failed).toHaveTextContent(CALLER_REFUSED)
    expect(failed).toHaveTextContent("configurationPackage.reset.failedUnchanged")
    expect(screen.queryByText("configurationPackage.reset.failed")).not.toBeInTheDocument()
    expect(failed).not.toHaveTextContent("Error resetting the tenant")
})

test("a reset that failed after locking the tenant shows why, and that it stays locked", async () => {
    const {rerender} = await startReset()
    mockTasks = failedTask("Error deleting the event realms", {
        reset_manifest: {election_event_ids: ["e1"]},
    })
    rerender(<TenantResetCard tenantId={TENANT} />)
    const failed = await screen.findByTestId("tenant-reset-failed")
    expect(failed).toHaveTextContent("Error deleting the event realms")
    expect(screen.getByText("configurationPackage.reset.failed")).toBeInTheDocument()
})

test("finishing a reset of a locked tenant that fails again says it stays locked", async () => {
    mockPreview = preview({resetting: true})
    const {rerender} = render(<TenantResetCard tenantId={TENANT} />)
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.finish"}))
    type("tenant-reset-confirmation", "RESET")
    fireEvent.click(confirmButton())
    expect(await screen.findByText("configurationPackage.reset.running")).toBeInTheDocument()
    mockTasks = failedTask(CALLER_REFUSED)
    rerender(<TenantResetCard tenantId={TENANT} />)
    const failed = await screen.findByTestId("tenant-reset-failed")
    expect(failed).toHaveTextContent(CALLER_REFUSED)
    expect(screen.getByText("configurationPackage.reset.failed")).toBeInTheDocument()
})

test("an admin who would lose their access is told why, and can't start the reset", () => {
    mockPreview = preview({
        refusals: [
            {
                kind: "caller_access",
                access: {
                    reason: "roles_lost",
                    roles: ["publish-election-write", "sign-generate-vvpat"],
                },
            },
        ],
    })
    openDialog()
    expect(screen.getByTestId("tenant-reset-refusals")).toHaveTextContent(
        'configurationPackage.reset.refusal.caller_access.roles_lost {"roles":"publish-election-write, sign-generate-vvpat"}'
    )
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeDisabled()
})

test("a task that can't be read leaves the outcome unknown and the dialog closable", async () => {
    const {rerender} = await startReset()
    mockTasks = []
    rerender(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-unknown")).toBeInTheDocument()
    expect(screen.getByRole("button", {name: "configurationPackage.reset.close"})).toBeEnabled()
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.checkAgain"}))
    expect(mockRefetchTask).toHaveBeenCalled()
    expect(mockReset).toHaveBeenCalledTimes(1)
})

test("a preview that fails to load shows the error and can be retried", () => {
    mockPreviewError = new Error("network down")
    openDialog()
    expect(screen.getByTestId("tenant-reset-preview-error")).toHaveTextContent("network down")
    mockRefetch.mockClear()
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.retry"}))
    expect(mockRefetch).toHaveBeenCalledWith({tenant_id: TENANT})
})

const alpha = {
    id: "22222222-2222-4222-8222-222222222222",
    slug: "alpha",
    election_events: [{id: "a1", name: "Alpha election"}],
    rows: 7,
    cast_ballots: 0,
    sealed_ballots: 0,
    refusals: [],
}
const beta = {
    ...alpha,
    id: "33333333-3333-4333-8333-333333333333",
    slug: "beta",
    election_events: [],
}
const choose = (slug: string) => fireEvent.click(screen.getByTestId(`tenant-reset-choose-${slug}`))

test("the administration tenant's reset lists the other tenants and keeps them unless ticked", async () => {
    mockPreview = preview({other_tenants: [alpha, beta]})
    openDialog()
    const listed = screen.getByTestId("tenant-reset-other-tenants")
    expect(listed).toHaveTextContent("configurationPackage.reset.otherTenants")
    expect(listed.querySelectorAll("input[type=checkbox]")).toHaveLength(2)
    expect(screen.queryByTestId("tenant-reset-tenants")).not.toBeInTheDocument()
    expect(screen.queryByTestId("tenant-reset-delete-alpha")).not.toBeInTheDocument()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeEnabled()
    fireEvent.click(confirmButton())
    await waitFor(() =>
        expect(mockReset).toHaveBeenCalledWith({
            variables: {
                tenant_id: TENANT,
                confirmation: "RESET",
                erase_ballots_confirmation: null,
                delete_tenant_ids: [],
                delete_tenants_confirmation: [],
            },
        })
    )
})

test("a tenant ticked is deleted once its slug is typed, and the others are kept", async () => {
    mockPreview = preview({other_tenants: [alpha, beta]})
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    choose("beta")
    expect(screen.getByTestId("tenant-reset-tenants")).toHaveTextContent(
        "configurationPackage.reset.deletesTenants"
    )
    expect(screen.queryByTestId("tenant-reset-delete-alpha")).not.toBeInTheDocument()
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-delete-beta", "bet")
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-delete-beta", " beta ")
    expect(confirmButton()).toBeEnabled()
    // Unticked again: nothing more to type.
    choose("beta")
    expect(confirmButton()).toBeEnabled()
    choose("beta")
    fireEvent.click(confirmButton())
    await waitFor(() =>
        expect(mockReset).toHaveBeenCalledWith({
            variables: {
                tenant_id: TENANT,
                confirmation: "RESET",
                erase_ballots_confirmation: null,
                delete_tenant_ids: [beta.id],
                delete_tenants_confirmation: ["beta"],
            },
        })
    )
})

test("a tenant that can't be deleted says why, and stops the reset only when ticked", () => {
    mockPreview = preview({
        other_tenants: [{...alpha, refusals: [{kind: "voting_open", election_event_id: "a1"}]}],
    })
    openDialog()
    expect(screen.getByTestId("tenant-reset-other-tenants")).toHaveTextContent(
        "configurationPackage.reset.tenantRefusals"
    )
    expect(screen.queryByTestId("tenant-reset-refusals")).not.toBeInTheDocument()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeEnabled()
    choose("alpha")
    type("tenant-reset-delete-alpha", "alpha")
    expect(screen.getByTestId("tenant-reset-refusals")).toHaveTextContent(
        "configurationPackage.reset.refusal.other_tenant"
    )
    expect(confirmButton()).toBeDisabled()
})

test("the erase phrase also lifts the ballot refusal of a tenant to delete", () => {
    const ballots = {kind: "ballots" as const, cast: 2, sealed: 0, overridable: true}
    const other = {
        kind: "other_tenant" as const,
        tenant_id: alpha.id,
        slug: "alpha",
        refusal: ballots,
    }
    expect(blockingRefusals([other], true)).toEqual([])
    expect(blockingRefusals([other], false)).toEqual([other])
    mockPreview = preview({other_tenants: [{...alpha, refusals: [ballots]}]})
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    expect(screen.queryByTestId("tenant-reset-phrase")).not.toBeInTheDocument()
    choose("alpha")
    type("tenant-reset-delete-alpha", "alpha")
    expect(confirmButton()).toBeDisabled()
    type("tenant-reset-phrase", "ERASE BALLOTS")
    expect(confirmButton()).toBeEnabled()
})

test("with nothing imported, ticking a tenant to delete is something to reset", () => {
    mockPreview = preview({refusals: [{kind: "nothing_to_reset"}], other_tenants: [beta]})
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeDisabled()
    choose("beta")
    type("tenant-reset-delete-beta", "beta")
    expect(confirmButton()).toBeEnabled()
})

test("the tenants ticked wait with the confirmation while the admin verifies with Gold", async () => {
    mockGold = false
    mockPreview = preview({other_tenants: [alpha, beta]})
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    choose("beta")
    type("tenant-reset-delete-beta", "beta")
    fireEvent.click(confirmButton())
    await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledTimes(1))
    expect(pending()).toMatchObject({
        deleteTenants: [beta.id],
        typedTenants: {[beta.id]: "beta"},
    })
})

test("back from Gold, the tenants ticked are deleted with the reset", async () => {
    savePending({deleteTenants: [beta.id], typedTenants: {[beta.id]: "beta"}})
    mockPreview = preview({other_tenants: [alpha, beta]})
    render(<TenantResetCard tenantId={TENANT} />)
    await waitFor(() =>
        expect(mockReset).toHaveBeenCalledWith({
            variables: {
                tenant_id: TENANT,
                confirmation: "RESET",
                erase_ballots_confirmation: null,
                delete_tenant_ids: [beta.id],
                delete_tenants_confirmation: ["beta"],
            },
        })
    )
})

test("back from Gold, a refused reset keeps what was typed until the dialog closes", async () => {
    savePending({deleteTenants: [beta.id], typedTenants: {[beta.id]: "beta"}})
    mockPreview = preview({
        refusals: [{kind: "voting_open", election_event_id: "e1"}],
        other_tenants: [alpha, beta],
    })
    const first = render(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-refusals")).toBeInTheDocument()
    first.unmount()
    const {rerender} = render(<TenantResetCard tenantId={TENANT} />)
    expect(await screen.findByTestId("tenant-reset-refusals")).toBeInTheDocument()
    expect(screen.getByTestId("tenant-reset-confirmation")).toHaveValue("RESET")
    expect(screen.getByTestId("tenant-reset-delete-beta")).toHaveValue("beta")
    // Allowed again later, it waits for the admin: it is not sent by itself.
    mockPreview = preview({other_tenants: [alpha, beta]})
    rerender(<TenantResetCard tenantId={TENANT} />)
    expect(confirmButton()).toBeEnabled()
    expect(mockReset).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole("button", {name: "configurationPackage.reset.cancel"}))
    expect(returnCode()).toBeNull()
    cleanup()
    render(<TenantResetCard tenantId={TENANT} />)
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
    expect(mockReset).not.toHaveBeenCalled()
})

test("a tenant whose ballots can't be counted says so, and stops the reset only when ticked", () => {
    mockPreview = preview({other_tenants: [{...alpha, refusals: [{kind: "ballots_unknown"}]}]})
    openDialog()
    type("tenant-reset-confirmation", "RESET")
    expect(confirmButton()).toBeEnabled()
    choose("alpha")
    type("tenant-reset-delete-alpha", "alpha")
    expect(screen.getByTestId("tenant-reset-refusals")).toHaveTextContent(
        "configurationPackage.reset.refusal.other_tenant"
    )
    // Not an erase phrase: it isn't known what it would erase.
    expect(screen.queryByTestId("tenant-reset-phrase")).not.toBeInTheDocument()
    expect(confirmButton()).toBeDisabled()
})
