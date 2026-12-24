/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen, within} from "@testing-library/react"
import {Publish} from "./Publish"
import {EPublishType} from "./EPublishType"

const mockGenerate = jest.fn()
const mockPublish = jest.fn()
const mockOtherMutation = jest.fn()
const mockNotify = jest.fn()
const mockRefetch = jest.fn()
const mockRefresh = jest.fn()
const mockUseQuery = jest.fn()
const mockUseGetOne = jest.fn()
const mockRecord = {id: "event", status: {}, presentation: {}}
const mockT = (key: string) => key
let mockPublication: {id: string; is_generated: boolean; annotations?: unknown} | undefined
let mockTask: {id: string; execution_status: string; logs: Array<{log_text: string}>} | undefined

jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useMutation: (query: string) => [
        query.includes("mutation GenerateBallotPublication")
            ? mockGenerate
            : query.includes("mutation PublishBallot")
              ? mockPublish
              : mockOtherMutation,
        {},
    ],
    useQuery: (query: string, options: {skip?: boolean}) => {
        mockUseQuery(query, options)
        return {
            data: options.skip
                ? undefined
                : {sequent_backend_tasks_execution: mockTask ? [mockTask] : []},
        }
    },
}))
jest.mock("react-admin", () => ({
    useNotify: () => mockNotify,
    useRefresh: () => mockRefresh,
    useRecordContext: () => mockRecord,
    useGetOne: (...args: unknown[]) => {
        mockUseGetOne(...args)
        return {refetch: mockRefetch, data: mockPublication}
    },
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: mockT, i18n: {language: "en"}}),
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isAuthorized: () => true,
        isGoldUser: () => false,
    }),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_POLL_INTERVAL_MS: 100, QUERY_FAST_POLL_INTERVAL_MS: 20},
    }),
}))
jest.mock("@/lib/helpers", () => ({convertToNumber: () => undefined}))
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("../../../../ui-core/src/types/CoreTypes"),
    ...jest.requireActual("../../../../ui-core/src/types/ElectionPresentation"),
    ...jest.requireActual("../../../../ui-core/src/types/ElectionEventPresentation"),
}))
jest.mock("./PublishList", () => ({
    PublishList: ({onGenerate, onView}: {onGenerate: () => void; onView: (id: string) => void}) =>
        require("react").createElement(
            "div",
            null,
            require("react").createElement("button", {onClick: onGenerate}, "Publish changes"),
            require("react").createElement(
                "button",
                {onClick: () => onView("publication")},
                "View publication"
            )
        ),
}))
jest.mock("./PublishGenerate", () => ({
    PublishGenerate: ({onPublish, onGenerate, onBack, status, data, skippedElections}: any) =>
        require("react").createElement(
            "div",
            null,
            require("react").createElement("button", {onClick: onPublish}, "Publish ballot"),
            require("react").createElement("button", {onClick: onGenerate}, "Retry generation"),
            require("react").createElement("button", {onClick: onBack}, "Back"),
            require("react").createElement(
                "span",
                {"data-testid": "detail-state"},
                `${status}/${data?.current?.ballot_publication_id ?? "empty"}`
            ),
            require("react").createElement(
                "span",
                {"data-testid": "skipped-elections"},
                (skippedElections ?? [])
                    .map(({election_id, reason}: {election_id: string; reason: string}) =>
                        [election_id, reason].join(":")
                    )
                    .join(",")
            )
        ),
}))
// CI runs tests before the workspace UI package is built.
jest.mock("@sequentech/ui-essentials", () => ({Dialog: () => null}), {virtual: true})
jest.mock("./EditPreview", () => ({EditPreview: () => null}))
jest.mock("./FiredTransitions", () => ({FiredTransitions: () => null}))
jest.mock("./SkippedElectionsAlert", () => ({SkippedElectionsAlert: () => null}))
jest.mock("./InitializationCountryDialog", () => ({InitializationCountryDialog: () => null}))
jest.mock("@/hooks/useSignedAction", () => ({
    useSignedAction: () => () => false,
    useOptionalSigningRequest: () => null,
}))
jest.mock("@/components/FormDialog", () => ({__esModule: true, default: () => null}))

const props = {electionEventId: "event", type: EPublishType.Event}

beforeEach(() => {
    jest.clearAllMocks()
    sessionStorage.clear()
    mockTask = undefined
    mockPublication = undefined
    mockOtherMutation.mockReset()
    mockGenerate.mockResolvedValue({
        data: {
            generate_ballot_publication: {
                ballot_publication_id: "publication",
                task_execution: {id: "task"},
            },
        },
    })
})

it("polls a running generation at the fast interval", async () => {
    render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    await screen.findByText("Publish ballot")
    const taskQueries = mockUseQuery.mock.calls.filter(([query]) =>
        query.includes("query GetTaskById(")
    )
    expect(taskQueries.at(-1)?.[1]).toMatchObject({
        variables: {task_id: "task"},
        skip: false,
        pollInterval: 20,
    })
})

it("polls the election's record only on the election's Publish tab", () => {
    const view = render(
        React.createElement(Publish, {
            ...props,
            electionId: "election",
            type: EPublishType.Election,
        })
    )
    expect(mockUseGetOne).toHaveBeenCalledWith(
        "sequent_backend_election",
        {id: "election"},
        {enabled: true, refetchInterval: 100}
    )
    mockUseGetOne.mockClear()
    view.rerender(React.createElement(Publish, props))
    expect(mockUseGetOne).toHaveBeenCalledWith(
        "sequent_backend_election",
        {id: undefined},
        {enabled: false, refetchInterval: 100}
    )
})

it("keeps an asynchronous generation failure visible on the publication details", async () => {
    const view = render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    await screen.findByText("Publish ballot")
    mockTask = {
        id: "task",
        execution_status: "FAILED",
        logs: [{log_text: "Error: Inconsistent event presentation within publication"}],
    }
    view.rerender(React.createElement(Publish, {...props, electionId: "election"}))
    await screen.findByText("Publish ballot")
    expect(screen.queryByText("Publish changes")).toBeNull()
    const alert = await screen.findByRole("alert")
    expect(within(alert).getByText(mockTask.logs[0].log_text)).toBeTruthy()
    view.rerender(React.createElement(Publish, {...props, electionId: "election2"}))
    expect(screen.getByRole("alert")).toBeTruthy()
    fireEvent.click(within(screen.getByRole("alert")).getByRole("button", {name: "Close"}))
    expect(screen.queryByRole("alert")).toBeNull()
})

it("shows a synchronous generation error persistently and clears it on retry", async () => {
    mockGenerate.mockRejectedValueOnce(new Error("Unable to queue generation\nPlease retry"))
    render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    const alert = await screen.findByRole("alert")
    expect(alert.textContent).toContain("Unable to queue generation\nPlease retry")
    await act(async () => fireEvent.click(screen.getByText("Retry generation")))
    await screen.findByText("Publish ballot")
    expect(screen.queryByRole("alert")).toBeNull()
    expect(mockGenerate).toHaveBeenCalledTimes(2)
})

it("does not apply a previous task's failure to a new generation", async () => {
    mockTask = {id: "older-task", execution_status: "FAILED", logs: [{log_text: "Old error"}]}
    render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    expect(mockGenerate).toHaveBeenCalledTimes(1)
    expect(screen.queryByRole("alert")).toBeNull()
    expect(screen.getByText("Publish ballot")).toBeTruthy()
})

it("keeps synchronous publication failures in the same persistent panel", async () => {
    mockPublish.mockRejectedValueOnce(new Error("Publication validation failed"))
    render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    await act(async () => fireEvent.click(screen.getByText("Publish ballot")))
    const alert = await screen.findByRole("alert")
    expect(within(alert).getByText("Publication validation failed")).toBeTruthy()
})

it("does not return to details when a generation finishes after Back", async () => {
    let resolve: (value: any) => void = () => {}
    mockGenerate.mockImplementationOnce(
        () =>
            new Promise((done) => {
                resolve = done
            })
    )
    render(React.createElement(Publish, props))
    fireEvent.click(screen.getByText("Publish changes"))
    fireEvent.click(screen.getByText("Back"))
    await act(async () =>
        resolve({
            data: {
                generate_ballot_publication: {
                    ballot_publication_id: "old",
                    task_execution: {id: "old-task"},
                },
            },
        })
    )
    expect(screen.getByText("Publish changes")).toBeTruthy()
    expect(screen.queryByText("Publish ballot")).toBeNull()
})

it("ignores a diff response from before regeneration", async () => {
    let resolve: (value: any) => void = () => {}
    mockOtherMutation.mockImplementationOnce(
        () =>
            new Promise((done) => {
                resolve = done
            })
    )
    mockPublication = {id: "publication", is_generated: true}
    render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    mockGenerate.mockResolvedValueOnce({
        data: {
            generate_ballot_publication: {
                ballot_publication_id: "new-publication",
                task_execution: {id: "new-task"},
            },
        },
    })
    await act(async () => fireEvent.click(screen.getByText("Retry generation")))
    await act(async () =>
        resolve({
            data: {
                get_ballot_publication_changes: {
                    current: {ballot_publication_id: "publication", ballot_styles: []},
                },
            },
        })
    )
    expect(screen.getByTestId("detail-state").textContent).toContain("/empty")
})

it("keeps a generated publication ready to retry after publishing fails", async () => {
    mockPublication = {id: "publication", is_generated: true}
    mockOtherMutation.mockResolvedValue({
        data: {
            get_ballot_publication_changes: {
                current: {ballot_publication_id: "publication", ballot_styles: []},
            },
        },
    })
    mockPublish.mockRejectedValueOnce(new Error("Publication validation failed"))
    render(React.createElement(Publish, props))
    await act(async () => fireEvent.click(screen.getByText("Publish changes")))
    const readyState = screen.getByTestId("detail-state").textContent
    await act(async () => fireEvent.click(screen.getByText("Publish ballot")))
    expect(screen.getByTestId("detail-state").textContent).toEqual(readyState)
})

describe("elections an event publication leaves out", () => {
    const skipped = [
        {election_id: "madrid", election_name: "Madrid Post", reason: "keys-ceremony-missing"},
        {election_id: "lisbon", election_name: null, reason: "keys-ceremony-unfinished"},
    ]
    const generated = (skippedElections: unknown) => ({
        data: {
            generate_ballot_publication: {
                ballot_publication_id: "publication",
                task_execution: {id: "task"},
                skipped_elections: skippedElections,
            },
        },
    })

    it("lists the ones an event-level Generate left out", async () => {
        mockGenerate.mockResolvedValueOnce(generated(skipped))
        render(React.createElement(Publish, props))
        await act(async () => fireEvent.click(screen.getByText("Publish changes")))
        expect(screen.getByTestId("skipped-elections").textContent).toBe(
            "madrid:keys-ceremony-missing,lisbon:keys-ceremony-unfinished"
        )
    })

    it("lists them again from the publication when it is opened", async () => {
        mockPublication = {
            id: "publication",
            is_generated: false,
            annotations: {skipped_elections: [skipped[0], {election_name: "No id"}]},
        }
        render(React.createElement(Publish, props))
        await act(async () => fireEvent.click(screen.getByText("View publication")))
        expect(screen.getByTestId("skipped-elections").textContent).toBe(
            "madrid:keys-ceremony-missing"
        )
    })

    it("lists none on a Post's Publish tab", async () => {
        mockGenerate.mockResolvedValueOnce(generated(skipped))
        mockPublication = {
            id: "publication",
            is_generated: false,
            annotations: {skipped_elections: skipped},
        }
        render(
            React.createElement(Publish, {
                ...props,
                electionId: "election",
                type: EPublishType.Election,
            })
        )
        await act(async () => fireEvent.click(screen.getByText("Publish changes")))
        expect(screen.getByTestId("skipped-elections").textContent).toBe("")
        await act(async () => fireEvent.click(screen.getByText("Back")))
        await act(async () => fireEvent.click(screen.getByText("View publication")))
        expect(screen.getByTestId("skipped-elections").textContent).toBe("")
    })
})
