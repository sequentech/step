/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import "@testing-library/jest-dom"
import {MonitoringHelpdeskDialog} from "./MonitoringHelpdeskDialog"
import {EHelpdeskIssueStatus, type MonitoringHelpdeskIssue} from "./types"

const ROLE = {headers: {"x-hasura-role": "monitoring-helpdesk-write"}}

const ISSUES: MonitoringHelpdeskIssue[] = [
    {
        id: "issue-2",
        post_id: "post-madrid",
        post: "Madrid",
        region: "north",
        category: "One-time code not received",
        status: EHelpdeskIssueStatus.OPEN,
        reported_at: "2026-01-15T11:40:00Z",
        resolved_at: null,
        external_id: "HD-1042",
    },
    {
        id: "issue-1",
        post_id: null,
        post: null,
        region: null,
        category: "Question about the voting period",
        status: EHelpdeskIssueStatus.RESOLVED,
        reported_at: "2026-01-14T16:05:00Z",
        resolved_at: "2026-01-14T17:30:00Z",
        external_id: null,
    },
]

let mockList: {issues: MonitoringHelpdeskIssue[]; total: number} | undefined
let mockListError: Error | undefined
const mockRefetch = jest.fn()
const mockRecord = jest.fn()
const mockSetStatus = jest.fn()
const mockQueryOptions: Array<Record<string, unknown>> = []
const mockMutationOptions: Array<Record<string, unknown>> = []

jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useQuery: (_query: string, options: Record<string, unknown>) => {
        mockQueryOptions.push(options)
        return {
            data: mockList ? {monitoringListHelpdeskIssues: mockList} : undefined,
            previousData: undefined,
            loading: false,
            error: mockListError,
            refetch: mockRefetch,
        }
    },
    useMutation: (document: string, options: Record<string, unknown>) => {
        mockMutationOptions.push(options)
        return [document.includes("monitoringRecordHelpdeskIssues") ? mockRecord : mockSetStatus]
    },
}))

// Exercise the real timezone formatter without loading the shared UI barrel.
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("../../../../ui-core/src/services/timeZones"),
}))

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options: Record<string, unknown> = {}) => {
            const values = Object.entries(options).filter(([name]) => name !== "defaultValue")
            return values.length ? `${key} ${JSON.stringify(Object.fromEntries(values))}` : key
        },
        i18n: {language: "en"},
    }),
}))

const renderDialog = (pinnedPost: string | null = null) =>
    render(
        <MonitoringHelpdeskDialog
            open
            onClose={jest.fn()}
            electionEventId="event"
            posts={[
                {key: "post-madrid", label: "Madrid", region: "north"},
                {key: "post-paris", label: "Paris", region: "south"},
            ]}
            regions={[
                {key: "north", label: "North"},
                {key: "south", label: "South"},
            ]}
            pinnedPost={pinnedPost}
            timeZone="Asia/Manila"
            refreshMs={30_000}
        />
    )

const rowOf = (category: string) =>
    within(screen.getByRole("rowheader", {name: category}).closest("tr") as HTMLElement)

const category = () => screen.getByRole("textbox", {name: /monitoring\.helpdesk\.log\.category/})

const logIssue = (text: string) => {
    fireEvent.change(category(), {target: {value: text}})
    fireEvent.click(screen.getByRole("button", {name: "monitoring.helpdesk.log.submit"}))
}

beforeEach(() => {
    mockList = {issues: ISSUES, total: ISSUES.length}
    mockListError = undefined
    mockRefetch.mockReset().mockResolvedValue({})
    mockRecord.mockReset().mockResolvedValue({})
    mockSetStatus.mockReset().mockResolvedValue({})
    mockQueryOptions.length = 0
    mockMutationOptions.length = 0
})

describe("MonitoringHelpdeskDialog", () => {
    it("lists the issues with the statuses each can move to, asked as the helpdesk role", () => {
        renderDialog()
        const open = rowOf("One-time code not received")
        expect(open.getByText("HD-1042")).toBeInTheDocument()
        expect(open.getByText("Madrid")).toBeInTheDocument()
        expect(open.getByText("North")).toBeInTheDocument()
        expect(open.getByText("monitoring.helpdesk.status.OPEN")).toBeInTheDocument()
        expect(
            open.getByRole("button", {name: "monitoring.helpdesk.actions.markInProgress"})
        ).toBeInTheDocument()
        expect(
            open.getByRole("button", {name: "monitoring.helpdesk.actions.markResolved"})
        ).toBeInTheDocument()
        const resolved = rowOf("Question about the voting period")
        expect(resolved.getAllByText("—")).toHaveLength(3)
        expect(
            resolved.getByRole("button", {name: "monitoring.helpdesk.actions.reopen"})
        ).toBeInTheDocument()
        expect(mockQueryOptions.at(-1)).toEqual(
            expect.objectContaining({
                variables: {
                    electionEventId: "event",
                    electionId: null,
                    status: null,
                    limit: 20,
                    offset: 0,
                },
                context: ROLE,
            })
        )
        expect(mockMutationOptions.length).toBeGreaterThan(0)
        for (const options of mockMutationOptions) {
            expect(options).toEqual({context: ROLE})
        }
    })

    it("says when the list is empty", () => {
        mockList = {issues: [], total: 0}
        renderDialog()
        expect(screen.getByText("monitoring.helpdesk.list.empty")).toBeInTheDocument()
        expect(screen.queryByRole("table")).toBeNull()
    })

    it("logs an issue as typed, trimmed, and says when the figures follow", async () => {
        renderDialog()
        const submit = screen.getByRole("button", {name: "monitoring.helpdesk.log.submit"})
        expect(submit).toBeDisabled()
        fireEvent.change(screen.getByRole("textbox", {name: "monitoring.helpdesk.log.reference"}), {
            target: {value: " HD-2001 "},
        })
        logIssue("  Ballot not shown ")
        await screen.findByText('monitoring.helpdesk.saved {"seconds":30}')
        expect(mockRecord).toHaveBeenCalledWith({
            variables: {
                electionEventId: "event",
                issues: [
                    {
                        category: "Ballot not shown",
                        status: EHelpdeskIssueStatus.OPEN,
                        external_id: "HD-2001",
                    },
                ],
            },
        })
        expect(mockRefetch).toHaveBeenCalled()
        expect(category()).toHaveValue("")
    })

    it("does not log an issue without a category", () => {
        renderDialog()
        logIssue("   ")
        expect(mockRecord).not.toHaveBeenCalled()
    })

    it("logs the issues of a pinned Post with its region", async () => {
        renderDialog("post-paris")
        logIssue("Ballot not shown")
        await waitFor(() =>
            expect(mockRecord).toHaveBeenCalledWith({
                variables: {
                    electionEventId: "event",
                    issues: [
                        {
                            category: "Ballot not shown",
                            status: EHelpdeskIssueStatus.OPEN,
                            post_id: "post-paris",
                            region: "south",
                        },
                    ],
                },
            })
        )
    })

    it("shows why logging failed and keeps what was typed", async () => {
        mockRecord.mockRejectedValue(new Error("offline"))
        renderDialog()
        logIssue("Ballot not shown")
        await screen.findByText("monitoring.errors.unknown")
        expect(category()).toHaveValue("Ballot not shown")
        expect(screen.queryByText(/^monitoring\.helpdesk\.saved/)).toBeNull()
        expect(mockRefetch).not.toHaveBeenCalled()
    })

    it("moves an issue to another status and asks for the list again", async () => {
        renderDialog()
        fireEvent.click(
            rowOf("One-time code not received").getByRole("button", {
                name: "monitoring.helpdesk.actions.markResolved",
            })
        )
        await screen.findByText('monitoring.helpdesk.saved {"seconds":30}')
        expect(mockSetStatus).toHaveBeenCalledWith({
            variables: {
                electionEventId: "event",
                issueId: "issue-2",
                status: EHelpdeskIssueStatus.RESOLVED,
            },
        })
        expect(mockRefetch).toHaveBeenCalled()
    })

    it("asks for the pending issues from the first page", () => {
        renderDialog()
        fireEvent.click(screen.getByRole("button", {name: "monitoring.helpdesk.list.PENDING"}))
        expect(mockQueryOptions.at(-1)).toEqual(
            expect.objectContaining({
                variables: expect.objectContaining({status: "PENDING", offset: 0}),
            })
        )
    })

    it("pages when the total exceeds a page", () => {
        mockList = {issues: ISSUES, total: 45}
        renderDialog()
        fireEvent.click(screen.getByRole("button", {name: "monitoring.dataTable.nextPage"}))
        expect(mockQueryOptions.at(-1)).toEqual(
            expect.objectContaining({
                variables: expect.objectContaining({limit: 20, offset: 20}),
            })
        )
    })

    it("says the list could not be loaded, and asks again", () => {
        mockList = undefined
        mockListError = new Error("offline")
        renderDialog()
        expect(
            screen.getByText("monitoring.helpdesk.list.failed monitoring.errors.unknown")
        ).toBeInTheDocument()
        fireEvent.click(screen.getByRole("button", {name: "monitoring.retry"}))
        expect(mockRefetch).toHaveBeenCalled()
    })
})
