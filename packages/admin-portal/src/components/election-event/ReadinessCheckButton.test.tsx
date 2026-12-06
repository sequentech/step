/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import {
    finalTestOf,
    linkedPeerOf,
    peerRefusalOf,
    peerSuggestionOf,
    ReadinessCheckButton,
    suggestedRoleOf,
} from "./ReadinessCheckButton"
import {IPermissions} from "@/types/keycloak"

const mockRun = jest.fn()
const mockPreflight = jest.fn()
const mockDownload = jest.fn()
const mockQuery = jest.fn()
const mockRefresh = jest.fn()
let mockAuthorized = true
let mockLanguage = "en"
const official = "22222222-2222-4222-8222-222222222222"
const tested = "33333333-3333-4333-8333-333333333333"
const other = "44444444-4444-4444-8444-444444444444"
const event = (id: string, name: string, archived = false) => ({
    id,
    presentation: {i18n: {en: {name}}},
    is_archived: archived,
})
const mockEvents = [
    event(official, "Official"),
    event(tested, "Rehearsal", true),
    event(other, "Other rehearsal"),
]
const report = (passed = true) => ({
    passed,
    checked_at: "2026-10-16T09:00:00Z",
    checks: ["configuration", "certified_voters", "official_zero", "tested_finished"].map(
        (kind) => ({
            kind,
            passed: passed || kind !== "certified_voters",
            message: "Server explanation",
        })
    ),
    evidence: {official: {event_id: official}, tested: {event_id: tested}},
    log_entry_id: passed ? "signed-entry-1" : null,
})

jest.mock("@apollo/client", () => ({
    gql: (strings: TemplateStringsArray) => strings.join(""),
    useMutation: (document: string) =>
        String(document).includes("ReadinessPreflight") ? [mockPreflight] : [mockRun],
    useQuery: (...args: unknown[]) => mockQuery(...args),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: mockLanguage}}),
}))
jest.mock("react-admin", () => ({useRefresh: () => mockRefresh}))
jest.mock("@sequentech/ui-core", () => ({
    downloadBlob: (...args: unknown[]) => mockDownload(...args),
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant-1"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthorized: () => mockAuthorized}),
}))
jest.mock("@/hooks/useAliasRenderer", () => ({
    useAliasRenderer: () => (value: {presentation: {i18n: {en: {name: string}}}}) =>
        value.presentation.i18n.en.name,
}))

beforeEach(() => {
    jest.clearAllMocks()
    mockAuthorized = true
    mockLanguage = "en"
    mockQuery.mockReturnValue({
        data: {sequent_backend_election_event: mockEvents},
        loading: false,
        refetch: jest.fn(),
    })
    mockRun.mockResolvedValue({data: {readiness_check: report()}})
    // Legacy events: no signed package made either a companion.
    mockPreflight.mockResolvedValue({
        data: {
            readiness_check: {
                preflight: true,
                unreachable: [],
                roles: {official: null, tested: null},
            },
        },
    })
    mockDownload.mockResolvedValue(undefined)
})

function open() {
    render(<ReadinessCheckButton event={event(official, "Official")} />)
    fireEvent.click(screen.getByRole("button", {name: "readiness.action"}))
}
const comparisonControl = () => screen.getByRole("combobox", {name: /^readiness\.rehearsal\.label/})
function select(name = "Rehearsal", label = "readiness.testedEvent") {
    fireEvent.change(screen.getByRole("combobox", {name: label}), {
        target: {value: name},
    })
    fireEvent.click(screen.getByRole("option", {name: new RegExp(name)}))
}
const runButton = () => screen.getByRole("button", {name: "readiness.run"})
/** Waits for the current pair's pre-flight to resolve its signed roles. */
async function ready() {
    await waitFor(() => expect(runButton()).toBeEnabled())
}
/** Runs once the current pair's signed roles are known. */
async function start() {
    await ready()
    fireEvent.click(runButton())
}
async function run() {
    await start()
    await screen.findByText("signed-entry-1")
}

it("does not expose the action or fetch events without readiness permission", () => {
    mockAuthorized = false
    render(<ReadinessCheckButton event={event(official, "Official")} />)
    expect(screen.queryByRole("button")).not.toBeInTheDocument()
    expect(mockQuery).not.toHaveBeenCalled()
})
it("requires a different tested event, including archived rehearsals", async () => {
    open()
    expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    select()
    await ready()
    expect(mockQuery.mock.calls[0][1]).toMatchObject({
        variables: {tenantId: "tenant-1", officialEventId: official},
        context: {headers: {"x-hasura-role": IPermissions.ELECTION_EVENT_READ}},
    })
})
it("runs as readiness-check and displays and downloads the signed report", async () => {
    open()
    select()
    await run()
    expect(mockRun).toHaveBeenCalledWith({
        variables: {official_event_id: official, tested_event_id: tested},
        context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
    })
    expect(screen.getByText("readiness.success")).toBeVisible()
    const rows = screen.getByRole("list", {name: "readiness.results"})
    expect(rows.children).toHaveLength(4)
    expect(screen.getByText("logsScreen.readiness.checks.tested_finished")).toBeVisible()
    expect(screen.queryByText("logsScreen.readiness.checks.publication")).not.toBeInTheDocument()
    expect(screen.getByText(/2026-10-16T09:00:00Z/)).toBeVisible()
    expect(mockRefresh).toHaveBeenCalledTimes(1)
    fireEvent.click(screen.getByRole("button", {name: "readiness.download"}))
    await waitFor(() => expect(mockDownload).toHaveBeenCalledTimes(1))
    const [blob, name] = mockDownload.mock.calls[0]
    expect(blob.type).toBe("application/json")
    expect(name).toBe(`readiness-${official}.json`)
    const contents = await new Promise<string>((resolve) => {
        const reader = new FileReader()
        reader.onload = () => resolve(String(reader.result))
        reader.readAsText(blob)
    })
    expect(JSON.parse(contents)).toEqual(report())
})
it("does not render an old passing official-publication check as a live row", async () => {
    const oldCheck = {kind: "publication", passed: true, message: "Legacy official publication"}
    const old = report()
    mockRun.mockResolvedValue({
        data: {readiness_check: {...old, checks: [...old.checks, oldCheck]}},
    })
    open()
    select()
    await run()
    expect(screen.getByText("readiness.success")).toBeVisible()
    expect(screen.queryByText(oldCheck.message)).not.toBeInTheDocument()
})
it("shows failed checks and retains their evidence for download", async () => {
    mockRun.mockResolvedValue({data: {readiness_check: report(false)}})
    open()
    select()
    await start()
    expect(await screen.findByText("readiness.failed")).toBeVisible()
    expect(screen.getByText("logsScreen.readiness.checks.certified_voters")).toBeVisible()
    expect(screen.getByRole("button", {name: "readiness.download"})).toBeEnabled()
    expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
    expect(mockRefresh).not.toHaveBeenCalled()
})
it("explains each failed check beside the server's own condition", async () => {
    const failed = report(false)
    failed.checks = failed.checks.map((check) =>
        check.kind === "certified_voters"
            ? {
                  ...check,
                  findings: [
                      {
                          code: "registry_count_changed",
                          event: "official",
                          area: "Area A",
                          values: {imported: "3", current: "4"},
                          message: "The official event's registry has 4 voters in area Area A",
                      },
                      {code: "future_check", event: "tested", message: "A newer server detail"},
                  ],
              }
            : check.kind === "official_zero"
              ? {...check, passed: false}
              : check
    )
    failed.checks.forEach((check, index) => (check.message = `Server condition ${index}`))
    mockRun.mockResolvedValue({data: {readiness_check: failed}})
    open()
    select()
    await start()
    expect(await screen.findByText("readiness.failed")).toBeVisible()
    for (const check of failed.checks) expect(screen.getByText(check.message)).toBeVisible()
    expect(screen.getByText("readiness.findings.registry_count_changed")).toBeVisible()
    expect(screen.getByText("A newer server detail")).toBeVisible()
    // An older server's failure has no findings: say so rather than invent one.
    expect(screen.getByText("readiness.noDetail")).toBeVisible()
})
it("shows the server's message when the check could not be completed", async () => {
    mockRun.mockResolvedValueOnce({
        data: null,
        errors: [
            {
                message:
                    "Readiness check could not be completed: the official event's evidence could not be read",
            },
        ],
    })
    open()
    select()
    await start()
    expect(await screen.findByText("readiness.error")).toBeVisible()
    expect(
        screen.getByText(
            "Readiness check could not be completed: the official event's evidence could not be read"
        )
    ).toBeVisible()
    mockRun.mockRejectedValueOnce(
        Object.assign(new Error("Response not successful"), {
            graphQLErrors: [{message: "The official and tested events must differ"}],
        })
    )
    fireEvent.click(screen.getByRole("button", {name: "readiness.run"}))
    expect(await screen.findByText("The official and tested events must differ")).toBeVisible()
    expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
})
it("lists the elections the admin's labels don't reach and blocks the check", async () => {
    mockPreflight.mockResolvedValue({
        data: {
            readiness_check: {
                preflight: true,
                unreachable: [
                    {
                        event: "tested",
                        event_id: tested,
                        election_id: "55555555-5555-4555-8555-555555555555",
                        permission_label: "ROME-TEST",
                        presentation: {i18n: {en: {name: "Rome TEST"}}},
                    },
                ],
                roles: {official: null, tested: null},
            },
        },
    })
    open()
    select()
    expect(await screen.findByText("readiness.labels.preflight")).toBeVisible()
    expect(mockPreflight).toHaveBeenCalledWith({
        variables: {official_event_id: official, tested_event_id: tested, preflight: true},
        context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
    })
    const list = screen.getByRole("list", {name: "readiness.labels.list"})
    expect(list.children).toHaveLength(1)
    expect(screen.getByText("readiness.labels.fix")).toBeVisible()
    expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    fireEvent.click(screen.getByRole("button", {name: "readiness.run"}))
    expect(mockRun).not.toHaveBeenCalled()
})
it("runs once the pre-flight finds nothing out of reach", async () => {
    open()
    select()
    await waitFor(() => expect(mockPreflight).toHaveBeenCalledTimes(1))
    expect(screen.queryByText("readiness.labels.preflight")).not.toBeInTheDocument()
    await run()
})
it.each([
    ["a transport failure", () => Promise.reject(new Error("Network unavailable"))],
    [
        "a GraphQL error beside an answer",
        () =>
            Promise.resolve({
                data: {
                    readiness_check: {
                        preflight: true,
                        unreachable: [],
                        roles: {official: null, tested: null},
                    },
                },
                errors: [{message: "denied"}],
            }),
    ],
    [
        "an older server's answer without roles",
        () => Promise.resolve({data: {readiness_check: {preflight: true, unreachable: []}}}),
    ],
    [
        "roles the server could not read",
        () =>
            Promise.resolve({
                data: {readiness_check: {preflight: true, unreachable: [], roles: null}},
            }),
    ],
    [
        "a role this client doesn't know",
        () =>
            Promise.resolve({
                data: {
                    readiness_check: {
                        preflight: true,
                        unreachable: [],
                        roles: {official: null, tested: "stl"},
                    },
                },
            }),
    ],
    [
        "an unreadable list of elections",
        () =>
            Promise.resolve({
                data: {
                    readiness_check: {
                        preflight: true,
                        unreachable: "unknown",
                        roles: {official: null, tested: null},
                    },
                },
            }),
    ],
])("blocks every comparison after %s until a retry resolves it", async (_name, failure) => {
    for (const [mode, label] of [
        ["production", "readiness.testedEvent"],
        ["rehearsal_official_ert", "readiness.rehearsal.roles.ert"],
    ]) {
        mockPreflight.mockClear()
        mockPreflight.mockImplementationOnce(failure)
        open()
        chooseComparison(mode)
        select("Rehearsal", label)
        expect(await screen.findByText("readiness.peer.unresolved")).toBeVisible()
        expect(runButton()).toBeDisabled()
        fireEvent.click(runButton())
        expect(mockRun).not.toHaveBeenCalled()
        // The retry asks again about the same pair, and only that.
        const refetch = mockQuery.mock.results[0].value.refetch
        fireEvent.click(screen.getByRole("button", {name: "readiness.retry"}))
        await ready()
        expect(mockPreflight).toHaveBeenCalledTimes(2)
        expect(mockPreflight.mock.calls[1]).toEqual(mockPreflight.mock.calls[0])
        expect(refetch).not.toHaveBeenCalled()
        expect(screen.queryByText("readiness.peer.unresolved")).not.toBeInTheDocument()
        cleanup()
    }
})
it.each([
    ["production", "readiness.testedEvent"],
    ["rehearsal_official_ert", "readiness.rehearsal.roles.ert"],
    ["rehearsal_official_stl", "readiness.rehearsal.roles.stl"],
    ["rehearsal_ert_stl", "readiness.rehearsal.roles.stl"],
])("never runs %s before the pair's signed roles arrive", async (mode, label) => {
    let answer!: (value: unknown) => void
    mockPreflight.mockImplementationOnce(
        () =>
            new Promise((resolve) => {
                answer = resolve
            })
    )
    open()
    chooseComparison(mode)
    select("Rehearsal", label)
    expect(screen.getByText("readiness.peer.pending")).toBeVisible()
    expect(runButton()).toBeDisabled()
    fireEvent.click(runButton())
    expect(mockRun).not.toHaveBeenCalled()
    expect(screen.queryByRole("button", {name: "readiness.retry"})).not.toBeInTheDocument()
    // Legacy events whose packages made neither a companion still compare.
    await act(async () => {
        answer(signedRoles(null, null))
    })
    await ready()
    expect(screen.queryByText("readiness.peer.pending")).not.toBeInTheDocument()
})
it("says plainly that a permission-label 403 recorded nothing", async () => {
    mockRun.mockResolvedValueOnce({
        data: null,
        errors: [
            {
                message: "Election outside the user's permission labels: ROME-TEST",
                extensions: {code: "readiness-outside-permission-labels"},
            },
        ],
    })
    open()
    select()
    await start()
    expect(await screen.findByText("readiness.labels.refused")).toBeVisible()
    expect(screen.queryByText("readiness.error")).not.toBeInTheDocument()
})
it("says a refusal before any write recorded nothing", async () => {
    mockRun.mockRejectedValueOnce(
        Object.assign(new Error("Response not successful"), {
            graphQLErrors: [
                {
                    message: "The official and tested events must differ",
                    extensions: {code: "InvalidReadinessCheck"},
                },
            ],
        })
    )
    open()
    select()
    await start()
    expect(await screen.findByText("readiness.refused")).toBeVisible()
    expect(screen.getByText("The official and tested events must differ")).toBeVisible()
    expect(screen.queryByText("readiness.error")).not.toBeInTheDocument()
})
it.each([
    ["transport failure", () => Promise.reject(new Error("Network unavailable"))],
    [
        "GraphQL failure with partial data",
        () => Promise.resolve({data: {readiness_check: report()}, errors: [{message: "denied"}]}),
    ],
    ["missing report", () => Promise.resolve({data: {readiness_check: null}})],
    [
        "unsigned pass",
        () => Promise.resolve({data: {readiness_check: {...report(), log_entry_id: null}}}),
    ],
    [
        "inconsistent verdict",
        () =>
            Promise.resolve({
                data: {readiness_check: {...report(false), passed: true, log_entry_id: "entry"}},
            }),
    ],
])("never displays success for %s and allows an explicit retry", async (_name, answer) => {
    mockRun.mockImplementationOnce(answer)
    open()
    select()
    await start()
    expect(await screen.findByText("readiness.error")).toBeVisible()
    expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
    expect(screen.queryByRole("button", {name: "readiness.download"})).not.toBeInTheDocument()
    await run()
})
it("disables duplicate submissions and changing the comparison while pending", async () => {
    let finish!: (value: unknown) => void
    mockRun.mockImplementationOnce(
        () =>
            new Promise((resolve) => {
                finish = resolve
            })
    )
    open()
    select()
    await start()
    expect(screen.getByRole("combobox", {name: "readiness.testedEvent"})).toBeDisabled()
    expect(comparisonControl()).toHaveAttribute("aria-disabled", "true")
    expect(screen.getByRole("button", {name: "readiness.running"})).toBeDisabled()
    fireEvent.click(screen.getByRole("button", {name: "readiness.running"}))
    expect(mockRun).toHaveBeenCalledTimes(1)
    await act(async () => {
        finish({data: {readiness_check: report()}})
    })
    expect(await screen.findByText("signed-entry-1")).toBeVisible()
})
it("clears the previous report when a different rehearsal is selected", async () => {
    open()
    select()
    await run()
    select("Other rehearsal")
    expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
    expect(screen.queryByText("signed-entry-1")).not.toBeInTheDocument()
})
it("does not permit running against an unavailable event list", async () => {
    mockQuery.mockReturnValue({loading: false, error: new Error("denied"), refetch: jest.fn()})
    open()
    expect(screen.getByText("readiness.eventsError")).toBeVisible()
    expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
})

it.each([
    ["en", ["Alpha 2", "alpha 10", "Ängel", "Zulu"]],
    ["sv", ["Alpha 2", "alpha 10", "Zulu", "Ängel"]],
])(
    "sorts displayed event names in %s with natural numbering, including archived events",
    (language, names) => {
        mockLanguage = language
        const events = [
            event(other, "Zulu"),
            event(tested, "alpha 10", true),
            event("fifth", "Ängel"),
            event("sixth", "Alpha 2"),
        ]
        mockQuery.mockReturnValue({data: {sequent_backend_election_event: events}, loading: false})
        open()
        fireEvent.mouseDown(screen.getByRole("combobox", {name: "readiness.testedEvent"}))
        expect(
            screen.getAllByRole("option").map((option) => option.textContent?.split(" · ")[0])
        ).toEqual(names)
        expect(events.map((event) => event.id)).toEqual([other, tested, "fifth", "sixth"])
    }
)

const rehearsalRoles = {
    rehearsal_ert_stl: ["ert", "stl"],
    rehearsal_official_ert: ["official", "ert"],
    rehearsal_official_stl: ["official", "stl"],
} as const
const rehearsal = (comparison: keyof typeof rehearsalRoles) => {
    const subset = comparison === "rehearsal_official_stl"
    return {
        comparison,
        verdict: subset ? "not_verified" : "consistent",
        checked_at: "2026-10-16T09:00:00Z",
        checks: [
            "configuration",
            "own_census",
            ...(subset ? ["census_subset"] : []),
            "lifecycle",
            "seal",
        ].map((kind) =>
            kind === "census_subset"
                ? {
                      kind,
                      verdict: "not_verified",
                      message: "Server condition",
                      findings: [
                          {
                              code: "subset_not_verified",
                              event: "both",
                              values: {missing: "stable_voter_identity"},
                              message: "Subset not verified",
                          },
                      ],
                  }
                : {kind, verdict: "consistent", message: "Server condition"}
        ),
        reference: {role: rehearsalRoles[comparison][0], evidence: {event_id: official}},
        compared: {role: rehearsalRoles[comparison][1], evidence: {event_id: tested}},
    }
}
function chooseComparison(mode: string) {
    fireEvent.mouseDown(comparisonControl())
    fireEvent.click(screen.getByRole("option", {name: `readiness.rehearsal.modes.${mode}`}))
}

it.each(Object.keys(rehearsalRoles) as Array<keyof typeof rehearsalRoles>)(
    "runs %s read-only with its discriminant and never shows a signed pass",
    async (mode) => {
        mockRun.mockResolvedValue({data: {readiness_check: rehearsal(mode)}})
        open()
        chooseComparison(mode)
        expect(screen.getByText("readiness.rehearsal.readOnly")).toBeVisible()
        const [current, selected] = rehearsalRoles[mode]
        expect(screen.getByText(`readiness.rehearsal.roles.${current}`)).toBeVisible()
        select("Rehearsal", `readiness.rehearsal.roles.${selected}`)
        await start()
        const verdict = mode === "rehearsal_official_stl" ? "not_verified" : "consistent"
        expect(await screen.findByText(`readiness.rehearsal.verdicts.${verdict}`)).toBeVisible()
        expect(mockRun).toHaveBeenCalledWith({
            variables: {official_event_id: official, tested_event_id: tested, comparison: mode},
            context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
        })
        expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
        expect(
            screen.queryByText("logsScreen.readiness.fields.log_entry_id")
        ).not.toBeInTheDocument()
        expect(mockRefresh).not.toHaveBeenCalled()
        if (mode === "rehearsal_official_stl") {
            expect(screen.getByText("readiness.rehearsal.checks.census_subset")).toBeVisible()
            expect(screen.getByText("readiness.rehearsal.chips.not_verified")).toBeVisible()
        }
        fireEvent.click(screen.getByRole("button", {name: "readiness.download"}))
        await waitFor(() => expect(mockDownload).toHaveBeenCalledTimes(1))
        expect(mockDownload.mock.calls[0][1]).toBe(`readiness-${mode}-${official}.json`)
    }
)
it("refuses a rehearsal answer that claims signed readiness or another mode", async () => {
    for (const forged of [
        {...rehearsal("rehearsal_ert_stl"), passed: true, log_entry_id: "signed-entry-1"},
        rehearsal("rehearsal_official_ert"),
        report(),
    ]) {
        mockRun.mockResolvedValueOnce({data: {readiness_check: forged}})
        open()
        chooseComparison("rehearsal_ert_stl")
        select("Rehearsal", "readiness.rehearsal.roles.stl")
        await start()
        expect(await screen.findByText("readiness.error")).toBeVisible()
        expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
        expect(screen.queryByText(/readiness\.rehearsal\.verdicts/)).not.toBeInTheDocument()
        cleanup()
    }
})
it("changing the comparison clears a previous signed report", async () => {
    open()
    select()
    await run()
    chooseComparison("rehearsal_official_ert")
    expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
    expect(screen.queryByText("signed-entry-1")).not.toBeInTheDocument()
})

describe("an official event imported with its final test", () => {
    const paired = {...event(official, "Official"), external_id: "ov-2028"}
    beforeEach(() => {
        mockQuery.mockReturnValue({
            data: {
                sequent_backend_election_event: [
                    {...event(other, "Other rehearsal"), external_id: "ov-2028-ert"},
                    {...event(tested, "Official"), external_id: "ov-2028-tfl"},
                ],
            },
            loading: false,
            refetch: jest.fn(),
        })
        render(<ReadinessCheckButton event={paired} />)
        fireEvent.click(screen.getByRole("button", {name: "readiness.action"}))
    })

    it("starts the production check from the final test and runs it against it", async () => {
        expect(screen.getByText("ov-2028")).toBeVisible()
        expect(screen.getByRole("combobox", {name: "readiness.testedEvent"})).toHaveValue(
            `Official · ov-2028-tfl · ${tested}`
        )
        await run()
        expect(mockRun).toHaveBeenCalledWith({
            variables: {official_event_id: official, tested_event_id: tested},
            context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
        })
    })

    it("refuses, and says why, an ERT explicitly chosen for the production check", () => {
        select("Other rehearsal")
        // Kept as chosen, never silently swapped or filtered away...
        expect(screen.getByRole("combobox", {name: "readiness.testedEvent"})).toHaveValue(
            `Other rehearsal · ov-2028-ert · ${other}`
        )
        // ...but never run as the signed check's tested event.
        expect(screen.getByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
        fireEvent.click(screen.getByRole("button", {name: "readiness.run"}))
        expect(mockRun).not.toHaveBeenCalled()
    })

    it("refuses the final test explicitly chosen as the rehearsal's ERT", () => {
        chooseComparison("rehearsal_official_ert")
        select("Official", "readiness.rehearsal.roles.ert")
        expect(screen.getByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })

    it.each([
        ["rehearsal_official_stl", "Other rehearsal"],
        ["rehearsal_official_stl", "Official"],
        ["rehearsal_ert_stl", "Other rehearsal"],
        ["rehearsal_ert_stl", "Official"],
    ])("refuses a companion as the STL of %s (%s)", (mode, name) => {
        chooseComparison(mode)
        select(name, "readiness.rehearsal.roles.stl")
        expect(screen.getByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })

    it("starts the official/ERT comparison from the ERT the import derived", async () => {
        mockRun.mockResolvedValue({
            data: {
                readiness_check: {
                    ...rehearsal("rehearsal_official_ert"),
                    compared: {role: "ert", evidence: {event_id: other}},
                },
            },
        })
        chooseComparison("rehearsal_official_ert")
        expect(screen.getByRole("combobox", {name: "readiness.rehearsal.roles.ert"})).toHaveValue(
            `Other rehearsal · ov-2028-ert · ${other}`
        )
        await start()
        expect(await screen.findByText("readiness.rehearsal.verdicts.consistent")).toBeVisible()
        expect(mockRun).toHaveBeenCalledWith({
            variables: {
                official_event_id: official,
                tested_event_id: other,
                comparison: "rehearsal_official_ert",
            },
            context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
        })
    })

    it("never carries the production peer into the ERT comparison", () => {
        // Explicitly re-choose the final test: a choice, not the preselection.
        select("Official", "readiness.testedEvent")
        chooseComparison("rehearsal_official_ert")
        expect(screen.getByRole("combobox", {name: "readiness.rehearsal.roles.ert"})).toHaveValue(
            `Other rehearsal · ov-2028-ert · ${other}`
        )
        // Back to production: the final test again, not the ERT.
        chooseComparison("production")
        expect(screen.getByRole("combobox", {name: "readiness.testedEvent"})).toHaveValue(
            `Official · ov-2028-tfl · ${tested}`
        )
    })

    it.each(["rehearsal_official_stl", "rehearsal_ert_stl"])(
        "preselects nothing for %s, whose peer no import derives",
        (mode) => {
            chooseComparison(mode)
            expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
        }
    )

    it("still shows a real official/ERT mismatch the server reports", async () => {
        const consistent = rehearsal("rehearsal_official_ert")
        mockRun.mockResolvedValue({
            data: {
                readiness_check: {
                    ...consistent,
                    verdict: "inconsistent",
                    checks: consistent.checks.map((check) =>
                        check.kind === "configuration"
                            ? {
                                  ...check,
                                  verdict: "inconsistent",
                                  findings: [
                                      {
                                          code: "configuration_differs",
                                          event: "both",
                                          message: "The configurations differ",
                                      },
                                  ],
                              }
                            : check
                    ),
                    compared: {role: "ert", evidence: {event_id: other}},
                },
            },
        })
        chooseComparison("rehearsal_official_ert")
        await start()
        expect(await screen.findByText("readiness.rehearsal.verdicts.inconsistent")).toBeVisible()
        expect(screen.getByText("readiness.rehearsal.chips.inconsistent")).toBeVisible()
        expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
    })
})

describe("an event whose display name only looks like a companion", () => {
    it("is never preselected without the derived external id", () => {
        mockQuery.mockReturnValue({
            data: {
                sequent_backend_election_event: [
                    {...event(other, "Official ERT"), external_id: "ov-2028-copy"},
                    {...event(tested, "Official"), external_id: null},
                ],
            },
            loading: false,
            refetch: jest.fn(),
        })
        render(
            <ReadinessCheckButton
                event={{...event(official, "Official"), external_id: "ov-2028"}}
            />
        )
        fireEvent.click(screen.getByRole("button", {name: "readiness.action"}))
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
        chooseComparison("rehearsal_official_ert")
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })
})

/** The pre-flight answer harvest sends (`PreflightRoles`, serialized). */
const signedRoles = (official: string | null, testedRole: string | null) => ({
    data: {
        readiness_check: {
            preflight: true,
            unreachable: [],
            roles: {official, tested: testedRole},
        },
    },
})

describe("the roles the signed packages recorded", () => {
    it("refuse an ERT the external id doesn't reveal as the production tested event", async () => {
        mockPreflight.mockResolvedValue(signedRoles(null, "ert"))
        open()
        select()
        expect(await screen.findByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
        fireEvent.click(screen.getByRole("button", {name: "readiness.run"}))
        expect(mockRun).not.toHaveBeenCalled()
    })

    it("refuse a final test as the rehearsal's ERT", async () => {
        mockPreflight.mockResolvedValue(signedRoles(null, "final-test"))
        open()
        chooseComparison("rehearsal_official_ert")
        select("Rehearsal", "readiness.rehearsal.roles.ert")
        expect(await screen.findByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })

    it("refuse a companion as the official side of the signed check", async () => {
        mockPreflight.mockResolvedValue(signedRoles("final-test", null))
        open()
        select()
        expect(await screen.findByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })

    it("never authorize a pair: the server's own refusal is still shown", async () => {
        mockPreflight.mockResolvedValue(signedRoles(null, "final-test"))
        mockRun.mockRejectedValueOnce(
            Object.assign(new Error("Response not successful"), {
                graphQLErrors: [
                    {
                        message: "The tested event is an ERT rehearsal",
                        extensions: {code: "InvalidReadinessCheck"},
                    },
                ],
            })
        )
        open()
        select()
        await start()
        expect(screen.queryByText("readiness.peer.refused")).not.toBeInTheDocument()
        expect(await screen.findByText("readiness.refused")).toBeVisible()
        expect(screen.getByText("The tested event is an ERT rehearsal")).toBeVisible()
        expect(screen.queryByText("readiness.success")).not.toBeInTheDocument()
    })

    it("are read only for the event they were asked about", async () => {
        const answers: Record<string, (value: unknown) => void> = {}
        mockPreflight.mockImplementation(
            ({variables}: {variables: {tested_event_id: string}}) =>
                new Promise((resolve) => {
                    answers[variables.tested_event_id] = resolve
                })
        )
        open()
        select("Rehearsal")
        select("Other rehearsal")
        await waitFor(() => expect(answers[other]).toBeDefined())
        // The answer about the event no longer chosen is never this pair's.
        await act(async () => {
            answers[tested](signedRoles(null, null))
        })
        expect(screen.getByText("readiness.peer.pending")).toBeVisible()
        expect(runButton()).toBeDisabled()
        await act(async () => {
            answers[other](signedRoles(null, null))
            answers[tested](signedRoles(null, "ert"))
        })
        expect(screen.queryByText("readiness.peer.refused")).not.toBeInTheDocument()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeEnabled()
        // Choosing it again asks again, and its own answer refuses it.
        select("Rehearsal")
        expect(screen.getByText("readiness.peer.pending")).toBeVisible()
        expect(runButton()).toBeDisabled()
        await act(async () => {
            answers[tested](signedRoles(null, "ert"))
        })
        expect(await screen.findByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })
})

describe("a derived external id several events carry", () => {
    beforeEach(() => {
        mockQuery.mockReturnValue({
            data: {
                sequent_backend_election_event: [
                    {...event(tested, "Final test A"), external_id: "ov-2028-tfl"},
                    {...event(other, "Final test B"), external_id: "ov-2028-tfl"},
                ],
            },
            loading: false,
            refetch: jest.fn(),
        })
        render(
            <ReadinessCheckButton
                event={{...event(official, "Official"), external_id: "ov-2028"}}
            />
        )
        fireEvent.click(screen.getByRole("button", {name: "readiness.action"}))
    })

    it("preselects neither and says why", () => {
        expect(screen.getByRole("combobox", {name: "readiness.testedEvent"})).toHaveValue("")
        expect(screen.getByText("readiness.peer.ambiguous")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })

    it("runs against the one the admin chose by its ID", async () => {
        mockRun.mockResolvedValue({
            data: {
                readiness_check: {
                    ...report(),
                    evidence: {official: {event_id: official}, tested: {event_id: other}},
                },
            },
        })
        select("Final test B")
        expect(screen.queryByText("readiness.peer.ambiguous")).not.toBeInTheDocument()
        await start()
        await screen.findByText("signed-entry-1")
        expect(mockRun).toHaveBeenCalledWith({
            variables: {official_event_id: official, tested_event_id: other},
            context: {headers: {"x-hasura-role": IPermissions.READINESS_CHECK}},
        })
    })
})

describe("a current event whose external id marks it as an ERT", () => {
    beforeEach(() => {
        mockQuery.mockReturnValue({
            data: {
                sequent_backend_election_event: [
                    {...event(tested, "Copy"), external_id: "ov-2028-ert-tfl"},
                    {...event(other, "STL"), external_id: "ov-2028-stl"},
                ],
            },
            loading: false,
            refetch: jest.fn(),
        })
        render(
            <ReadinessCheckButton
                event={{...event(official, "Official ERT"), external_id: "ov-2028-ert"}}
            />
        )
        fireEvent.click(screen.getByRole("button", {name: "readiness.action"}))
    })

    it("derives no companion of its own and is never the signed check's official side", () => {
        expect(screen.getByRole("combobox", {name: "readiness.testedEvent"})).toHaveValue("")
        select("STL")
        expect(screen.getByText("readiness.peer.refused")).toBeVisible()
        expect(screen.getByRole("button", {name: "readiness.run"})).toBeDisabled()
    })

    it("is still compared as the ERT of the ERT/STL rehearsal", async () => {
        chooseComparison("rehearsal_ert_stl")
        select("STL", "readiness.rehearsal.roles.stl")
        await ready()
        expect(screen.queryByText("readiness.peer.refused")).not.toBeInTheDocument()
    })
})

describe("signed roles behind renamed or noncanonical external ids", () => {
    const fifth = "55555555-5555-4555-8555-555555555555"
    beforeEach(() => {
        mockQuery.mockReturnValue({
            data: {
                sequent_backend_election_event: [
                    {...event(tested, "Final test"), external_id: "ov-2028-tfl"},
                    {...event(other, "Renamed"), external_id: "ov-2028-dress"},
                    {...event(fifth, "Unlabelled"), external_id: null},
                ],
            },
            loading: false,
            refetch: jest.fn(),
        })
    })
    const answers: Record<string, Array<(value: unknown) => void>> = {}
    const answer = async (id: string, value: unknown) => {
        await waitFor(() => expect(answers[id]?.length).toBeGreaterThan(0))
        await act(async () => {
            answers[id].shift()!(value)
        })
    }
    function openPaired() {
        for (const id of Object.keys(answers)) delete answers[id]
        mockPreflight.mockImplementation(
            ({variables}: {variables: {tested_event_id: string}}) =>
                new Promise((resolve) => {
                    const id = variables.tested_event_id
                    answers[id] = [...(answers[id] ?? []), resolve]
                })
        )
        render(
            <ReadinessCheckButton
                event={{...event(official, "Official"), external_id: "ov-2028"}}
            />
        )
        fireEvent.click(screen.getByRole("button", {name: "readiness.action"}))
    }

    it("never runs a renamed signed final test as the ERT, before or after its role", async () => {
        openPaired()
        chooseComparison("rehearsal_official_ert")
        select("Renamed", "readiness.rehearsal.roles.ert")
        // Its external id suggests nothing: the signed role must decide.
        expect(screen.queryByText("readiness.peer.refused")).not.toBeInTheDocument()
        expect(screen.getByText("readiness.peer.pending")).toBeVisible()
        expect(runButton()).toBeDisabled()
        fireEvent.click(runButton())
        // The preselected final test's late answer is stale for this pair.
        await answer(tested, signedRoles(null, null))
        expect(runButton()).toBeDisabled()
        await answer(other, signedRoles(null, "final-test"))
        expect(screen.getByText("readiness.peer.refused")).toBeVisible()
        expect(screen.queryByText("readiness.peer.pending")).not.toBeInTheDocument()
        expect(runButton()).toBeDisabled()
        fireEvent.click(runButton())
        expect(mockRun).not.toHaveBeenCalled()
        // The same event is the signed check's tested event, as harvest allows.
        chooseComparison("production")
        select("Renamed")
        await answer(other, signedRoles(null, "final-test"))
        expect(screen.queryByText("readiness.peer.refused")).not.toBeInTheDocument()
        await ready()
    })

    it.each([
        ["production", "readiness.testedEvent", "ert", true],
        ["production", "readiness.testedEvent", "final-test", false],
        ["rehearsal_official_ert", "readiness.rehearsal.roles.ert", "final-test", true],
        ["rehearsal_official_ert", "readiness.rehearsal.roles.ert", "ert", false],
        ["rehearsal_official_stl", "readiness.rehearsal.roles.stl", "ert", true],
        ["rehearsal_official_stl", "readiness.rehearsal.roles.stl", "final-test", true],
        ["rehearsal_ert_stl", "readiness.rehearsal.roles.stl", "ert", true],
        ["rehearsal_ert_stl", "readiness.rehearsal.roles.stl", "final-test", true],
    ])("%s with a renamed signed %s refuses it: %s", async (mode, label, role, refused) => {
        openPaired()
        chooseComparison(mode)
        select("Unlabelled", label)
        expect(runButton()).toBeDisabled()
        await answer(fifth, signedRoles(null, role))
        if (refused) {
            expect(screen.getByText("readiness.peer.refused")).toBeVisible()
            expect(runButton()).toBeDisabled()
        } else {
            expect(screen.queryByText("readiness.peer.refused")).not.toBeInTheDocument()
            await ready()
        }
    })

    it("refuses a renamed signed companion as the official side in every mode", async () => {
        for (const [mode, label] of [
            ["production", "readiness.testedEvent"],
            ["rehearsal_official_ert", "readiness.rehearsal.roles.ert"],
            ["rehearsal_official_stl", "readiness.rehearsal.roles.stl"],
        ]) {
            openPaired()
            chooseComparison(mode)
            select("Unlabelled", label)
            await answer(fifth, signedRoles("ert", null))
            expect(screen.getByText("readiness.peer.refused")).toBeVisible()
            expect(runButton()).toBeDisabled()
            cleanup()
        }
        expect(mockRun).not.toHaveBeenCalled()
    })
})

describe("peerRefusalOf", () => {
    const current = {id: official, presentation: null, external_id: "ov-2028"}
    const candidate = (externalId: string | null) => ({
        ...event(tested, "Candidate"),
        external_id: externalId,
    })

    it.each([
        ["production", "ov-2028-tfl", null],
        ["production", "ov-2028-ert", "tested"],
        ["rehearsal_official_ert", "ov-2028-ert", null],
        ["rehearsal_official_ert", "ov-2028-tfl", "tested"],
        ["rehearsal_official_stl", "ov-2028-stl", null],
        ["rehearsal_official_stl", "ov-2028-ert", "tested"],
        ["rehearsal_official_stl", "ov-2028-tfl", "tested"],
        ["rehearsal_ert_stl", "ov-2028-ert", "tested"],
        ["rehearsal_ert_stl", "ov-2028-tfl", "tested"],
    ] as const)("%s with %s refuses side %s", (mode, externalId, side) => {
        expect(peerRefusalOf(mode, current, candidate(externalId), null)?.side ?? null).toBe(side)
    })

    it("prefers the signed role, and fails closed on the external id without one", () => {
        expect(peerRefusalOf("production", current, candidate(null), null)).toBeNull()
        expect(
            peerRefusalOf("production", current, candidate(null), {official: null, tested: "ert"})
        ).toEqual({
            side: "tested",
            slot: "tested",
            role: "ert",
            source: "signed",
            externalId: null,
        })
        // A signed "not a companion" never lets a legacy ERT through.
        expect(
            peerRefusalOf("production", current, candidate("x-ert"), {official: null, tested: null})
        ).toMatchObject({role: "ert", source: "external_id", externalId: "x-ert"})
        expect(
            peerRefusalOf("rehearsal_official_ert", current, candidate(null), {
                official: "ert",
                tested: null,
            })
        ).toMatchObject({side: "official", slot: "official", role: "ert", source: "signed"})
    })
})

it("reads only the companion suffixes as suggested roles", () => {
    expect(suggestedRoleOf("ov-2028-tfl")).toBe("final-test")
    expect(suggestedRoleOf("ov-2028-ert")).toBe("ert")
    expect(suggestedRoleOf("ov-2028-tfl-2")).toBeNull()
    expect(suggestedRoleOf("ov-2028-stl")).toBeNull()
    expect(suggestedRoleOf(null)).toBeNull()
})

it("derives each companion only from the configuration's external id", () => {
    const options = [
        {...event(tested, "Official"), external_id: "ov-2028-tfl"},
        {...event(other, "Official ERT"), external_id: "ov-2028-ert"},
    ]
    const paired = {id: official, presentation: null, external_id: "ov-2028"}
    expect(linkedPeerOf("production", paired, options)?.id).toBe(tested)
    expect(linkedPeerOf("rehearsal_official_ert", paired, options)?.id).toBe(other)
    expect(linkedPeerOf("rehearsal_official_stl", paired, options)).toBeNull()
    expect(linkedPeerOf("rehearsal_ert_stl", paired, options)).toBeNull()
    expect(
        linkedPeerOf("rehearsal_official_ert", {...paired, external_id: null}, options)
    ).toBeNull()
    // Never the first of several events carrying the derived external id.
    const twice = [...options, {...event("fifth", "Copy"), external_id: "ov-2028-tfl"}]
    expect(peerSuggestionOf("production", paired, twice)).toEqual({
        peer: null,
        ambiguous: "ov-2028-tfl",
    })
    expect(peerSuggestionOf("rehearsal_official_ert", paired, twice).peer?.id).toBe(other)
    // A companion derives no companions of its own.
    const companion = {...paired, external_id: "ov-2028-ert"}
    const nested = [{...event(tested, "Nested"), external_id: "ov-2028-ert-tfl"}]
    expect(peerSuggestionOf("production", companion, nested)).toEqual({
        peer: null,
        ambiguous: null,
    })
})

it("preselects nothing for an event that names no final test", () => {
    expect(
        finalTestOf({id: official, presentation: null, external_id: null}, [
            {...event(tested, "Official"), external_id: "-tfl"},
        ])
    ).toBeNull()
    expect(
        finalTestOf({id: official, presentation: null, external_id: "ov-2028"}, [
            {...event(tested, "Official"), external_id: "ov-2028-tfl-2"},
            {...event(other, "Other"), external_id: null},
        ])
    ).toBeNull()
})
