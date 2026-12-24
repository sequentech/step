/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen} from "@testing-library/react"
import {EPublishActions} from "@/types/publishActions"
import {Publish} from "./Publish"
import {EPublishType} from "./EPublishType"

interface IMockPublication {
    id: string
    is_generated: boolean
    annotations?: {task_execution_id?: string}
}

const mockGenerate = jest.fn()
const mockPublish = jest.fn()
const mockGetChanges = jest.fn()
const mockNotify = jest.fn()
const mockRefetch = jest.fn()
const mockReauth = jest.fn()
const mockPollInterval = jest.fn()
const mockRecord = {id: "event", status: {}, presentation: {}}
const mockT = (key: string) => key
let mockIsGold = false
let mockIsTaskLoading = false
let mockPublication: IMockPublication | undefined
let mockTasks: Array<{id: string; execution_status: string; logs?: Array<{log_text: string}>}> = []

jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useMutation: (query: string) => [
        query.includes("mutation GenerateBallotPublication")
            ? mockGenerate
            : query.includes("mutation PublishBallot")
              ? mockPublish
              : mockGetChanges,
        {},
    ],
    useQuery: (
        _query: string,
        options: {skip?: boolean; pollInterval?: number; variables: {task_id?: string}}
    ) => {
        mockPollInterval(options.pollInterval)
        return {
            loading: mockIsTaskLoading,
            data: options.skip
                ? undefined
                : {
                      sequent_backend_tasks_execution: mockTasks.filter(
                          ({id}) => id === options.variables.task_id
                      ),
                  },
        }
    },
}))
jest.mock("react-admin", () => ({
    useNotify: () => mockNotify,
    useRefresh: () => jest.fn(),
    useRecordContext: () => mockRecord,
    useGetOne: (_resource: string, {id}: {id: string | null}) => ({
        refetch: mockRefetch,
        data: mockPublication?.id === id ? mockPublication : undefined,
    }),
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: mockT})}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isAuthorized: () => true,
        isGoldUser: () => mockIsGold,
        reauthWithGold: (url: string) => mockReauth(url),
    }),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_FAST_POLL_INTERVAL_MS: 100},
    }),
}))
jest.mock("@/lib/helpers", () => ({convertToNumber: () => undefined}))
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("../../../../ui-core/src/types/CoreTypes"),
    ...jest.requireActual("../../../../ui-core/src/types/ElectionPresentation"),
    ...jest.requireActual("../../../../ui-core/src/types/ElectionEventPresentation"),
}))
jest.mock("./PublishList", () => ({
    PublishList: ({onView, onFollow, onReview}: any) =>
        [
            ["View", onView],
            ["Follow", onFollow],
            ["Publish these changes", onReview],
        ].map(([label, open]) =>
            require("react").createElement(
                "button",
                {key: label, onClick: () => open("saved")},
                label
            )
        ),
}))
jest.mock("./PublishGenerate", () => ({
    PublishGenerate: ({onPublish, onGenerate, onBack, readOnly, pendingStatus, data}: any) => {
        const {createElement} = require("react")
        return createElement(
            "div",
            null,
            createElement("h1", null, readOnly ? "Publication" : "Review"),
            createElement("button", {onClick: onPublish}, "Publish ballot"),
            createElement("button", {onClick: onGenerate}, "Regenerate"),
            createElement("button", {onClick: onBack}, "Back"),
            createElement("span", {"data-testid": "pending"}, pendingStatus ?? "NONE"),
            createElement("span", {"data-testid": "changes"}, data?.current?.title ?? "none")
        )
    },
}))
// CI runs tests before the workspace UI package is built.
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Dialog: ({open, handleClose}: {open: boolean; handleClose: Function}) =>
            open
                ? ["Confirm", "Cancel"].map((label) =>
                      require("react").createElement(
                          "button",
                          {key: label, onClick: () => handleClose(label === "Confirm")},
                          label
                      )
                  )
                : null,
    }),
    {virtual: true}
)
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
const element = (extra = {}) => React.createElement(Publish, {...props, ...extra})
const click = (text: string) => act(async () => fireEvent.click(screen.getByText(text)))
const pending = () => screen.getByTestId("pending").textContent
const changes = () => screen.getByTestId("changes").textContent
const generatedNotices = () =>
    mockNotify.mock.calls.filter(([message]) => message === "publish.notifications.generated")
const storeReview = (review: object) =>
    sessionStorage.setItem(EPublishActions.PENDING_PUBLISH_REVIEW, JSON.stringify(review))

beforeEach(() => {
    jest.clearAllMocks()
    sessionStorage.clear()
    mockIsGold = false
    mockIsTaskLoading = false
    mockPublication = {id: "saved", is_generated: true}
    mockTasks = []
    mockReauth.mockResolvedValue(undefined)
    mockPublish.mockResolvedValue({data: {publish_ballot: {ballot_publication_id: "saved"}}})
    mockGetChanges.mockResolvedValue({
        data: {get_ballot_publication_changes: {current: {title: "after"}}},
    })
})

describe("publishing a saved publication", () => {
    it("opens its review, and publishes only from there", async () => {
        mockIsGold = true
        render(element())
        await click("Publish these changes")
        expect(screen.getByText("Review")).toBeTruthy()
        expect(changes()).toBe("after")
        // Nothing was generated now
        expect(mockNotify).not.toHaveBeenCalled()
        expect(mockPublish).not.toHaveBeenCalled()
        // The sign-in was recent when the review was opened, as when generating
        mockIsGold = false
        await click("Publish ballot")
        expect(mockPublish).toHaveBeenCalledWith({
            variables: {electionEventId: "event", ballotPublicationId: "saved"},
        })
        expect(mockGenerate).not.toHaveBeenCalled()
    })

    it("asks to sign in again before opening the review", async () => {
        render(element())
        await click("Publish these changes")
        expect(screen.queryByText("Review")).toBeNull()
        expect(mockReauth).not.toHaveBeenCalled()
        await click("Confirm")
        expect(new URL(mockReauth.mock.calls[0][0]).searchParams.get("tabId")).toBe("publish")
        expect(
            JSON.parse(sessionStorage.getItem(EPublishActions.PENDING_PUBLISH_REVIEW) ?? "null")
        ).toEqual({electionEventId: "event", ballotPublicationId: "saved"})
        // Not the flag that generates a new publication
        expect(sessionStorage.getItem(EPublishActions.PENDING_PUBLISH_ACTION)).toBeNull()
    })

    it("does nothing when signing in again is cancelled", async () => {
        render(element())
        await click("Publish these changes")
        await click("Cancel")
        expect(screen.queryByText("Confirm")).toBeNull()
        expect(screen.queryByText("Review")).toBeNull()
        expect(mockReauth).not.toHaveBeenCalled()
        expect(sessionStorage).toHaveLength(0)
    })
})

describe("after signing in again", () => {
    it("reopens the review, and neither publishes nor generates", async () => {
        mockIsGold = true
        storeReview({electionEventId: "event", ballotPublicationId: "saved"})
        await act(async () => {
            render(element())
        })
        expect(screen.getByText("Review")).toBeTruthy()
        expect(changes()).toBe("after")
        expect(mockPublish).not.toHaveBeenCalled()
        expect(mockGenerate).not.toHaveBeenCalled()
        expect(sessionStorage).toHaveLength(0)
    })

    it.each([
        ["the sign-in didn't happen", false, {electionEventId: "event"}],
        ["it was for another event", true, {electionEventId: "other"}],
        ["it was for an election", true, {electionEventId: "event", electionId: "election"}],
    ])("stays in the list if %s", async (_name, isGold, scope) => {
        mockIsGold = isGold
        storeReview({...scope, ballotPublicationId: "saved"})
        await act(async () => {
            render(element())
        })
        expect(screen.getByText("View")).toBeTruthy()
        expect(mockReauth).not.toHaveBeenCalled()
        expect(sessionStorage).toHaveLength(0)
    })
})

describe("coming back while the ballots are being generated", () => {
    beforeEach(() => {
        mockPublication = {
            id: "saved",
            is_generated: false,
            annotations: {task_execution_id: "saved-task"},
        }
        mockTasks = [{id: "saved-task", execution_status: "IN_PROGRESS"}]
    })

    it("shows the progress, then the review, and asks to sign in before publishing", async () => {
        const view = render(element())
        await click("Follow")
        expect(screen.getByText("Review")).toBeTruthy()
        expect(pending()).toBe("GENERATING")
        expect(mockPollInterval).toHaveBeenLastCalledWith(100)
        expect(mockGetChanges).not.toHaveBeenCalled()

        mockTasks = [{id: "saved-task", execution_status: "SUCCESS"}]
        mockRefetch.mockClear()
        await act(async () => view.rerender(element({showList: ""})))
        expect(mockRefetch).toHaveBeenCalledTimes(1)
        expect(mockPollInterval).toHaveBeenLastCalledWith(0)
        // Until the publication itself arrives, the progress stays
        expect(pending()).toBe("GENERATING")

        mockPublication = {id: "saved", is_generated: true}
        await act(async () => view.rerender(element()))
        expect(pending()).toBe("NONE")
        expect(changes()).toBe("after")
        expect(generatedNotices()).toEqual([["publish.notifications.generated", {type: "success"}]])

        await click("Publish ballot")
        expect(mockPublish).not.toHaveBeenCalled()
        await click("Confirm")
        expect(mockReauth).toHaveBeenCalledTimes(1)
        expect(sessionStorage.getItem(EPublishActions.PENDING_PUBLISH_REVIEW)).toContain("saved")

        // It was announced once, and opening it again generates nothing
        await click("Back")
        await click("Follow")
        expect(changes()).toBe("after")
        expect(generatedNotices()).toHaveLength(1)
    })

    it("doesn't announce ballots that were ready before the progress was seen", async () => {
        // The answers are from the last visit, and the task ended since then
        mockIsTaskLoading = true
        const view = render(element())
        await click("Follow")
        mockIsTaskLoading = false
        mockTasks = [{id: "saved-task", execution_status: "SUCCESS"}]
        mockPublication = {id: "saved", is_generated: true}
        await act(async () => view.rerender(element({showList: ""})))
        expect(changes()).toBe("after")
        expect(mockNotify).not.toHaveBeenCalled()
    })

    it("follows it read only for people who only look at it", async () => {
        render(element())
        await click("View")
        expect(screen.getByText("Publication")).toBeTruthy()
        expect(pending()).toBe("GENERATING")
    })

    it.each(["FAILED", "CANCELLED"])(
        "says why it stopped when it %s, each time",
        async (status) => {
            mockTasks = [
                {
                    id: "saved-task",
                    execution_status: status,
                    logs: [{log_text: "No keys ceremony"}],
                },
            ]
            render(element())
            for (let visit = 0; visit < 2; visit++) {
                await click("View")
                expect(screen.getByRole("alert").textContent).toContain("No keys ceremony")
                expect(pending()).toBe("NONE")
                await click("Back")
            }
            // It's an old failure, so it isn't announced as if it had just happened
            expect(mockNotify).not.toHaveBeenCalled()
        }
    )

    it.each([
        ["its task is gone", {task_execution_id: "deleted-task"}],
        ["it has no task", undefined],
    ])("says that there are no ballots if %s", async (_name, annotations) => {
        mockPublication = {id: "saved", is_generated: false, annotations}
        render(element())
        await click("View")
        expect(pending()).toBe("NOT_GENERATED")
    })

    it("stops asking for a task that is gone", async () => {
        mockTasks = []
        render(element())
        await click("View")
        expect(mockPollInterval).toHaveBeenCalledWith(100)
        expect(mockPollInterval).toHaveBeenLastCalledWith(0)
    })

    it("keeps asking for a task that was just started here", async () => {
        mockIsGold = true
        mockGenerate.mockResolvedValue({
            data: {
                generate_ballot_publication: {
                    ballot_publication_id: "new",
                    task_execution: {id: "new-task"},
                },
            },
        })
        const view = render(element())
        await click("Follow")
        mockPublication = {
            id: "new",
            is_generated: false,
            annotations: {task_execution_id: "new-task"},
        }
        await click("Regenerate")
        // Its row can't be read yet
        expect(pending()).toBe("GENERATING")
        expect(mockPollInterval).toHaveBeenLastCalledWith(100)

        mockTasks = [{id: "new-task", execution_status: "SUCCESS"}]
        await act(async () => view.rerender(element({showList: ""})))
        expect(mockPollInterval).toHaveBeenLastCalledWith(0)
        expect(mockNotify).not.toHaveBeenCalled()

        mockPublication = {id: "new", is_generated: true}
        await act(async () => view.rerender(element()))
        expect(changes()).toBe("after")
        expect(generatedNotices()).toHaveLength(1)
    })
})
