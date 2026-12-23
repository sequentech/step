// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS} from "@/__stories__/fixtures"
import {EHelpdeskIssueStatus, type MonitoringHelpdeskIssue} from "./types"
import {MonitoringHelpdeskDialog} from "./MonitoringHelpdeskDialog"
import {
    HELPDESK_ISSUES,
    HELPDESK_OPERATIONS,
    POSTS,
    getDashboardResponse,
    helpdeskHandlers,
    manyHelpdeskIssues,
} from "./__stories__/MonitoringFixture"

interface Scenario {
    onClose: () => void
    issues: MonitoringHelpdeskIssue[]
    /** list-issues fails. */
    failing?: boolean
    /** Harvest's refusal of record-issues, as `extensions.code`. */
    recordRefusal?: string
    pinnedPost?: string | null
}

let graphql: ReturnType<typeof graphqlBoundary>

function Fixture({onClose, pinnedPost}: Scenario) {
    const response = getDashboardResponse({pinnedPost})
    return (
        <AdminStoryProvider boundary={graphql}>
            <MonitoringHelpdeskDialog
                open
                onClose={onClose}
                electionEventId={STORY_IDS.event}
                posts={response.scope_options.posts}
                regions={response.scope_options.regions}
                pinnedPost={response.pinned_post}
                timeZone={response.time_zone}
                refreshMs={(response.refresh_seconds ?? 30) * 1000}
            />
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Monitoring/MonitoringHelpdeskDialog",
    component: MonitoringHelpdeskDialog,
    args: {onClose: fn(), issues: HELPDESK_ISSUES},
    beforeEach: async ({args}) => {
        graphql = graphqlBoundary(
            helpdeskHandlers(args.issues, {
                failing: args.failing,
                recordRefusal: args.recordRefusal,
            }),
            {schema: true, unvalidated: HELPDESK_OPERATIONS}
        )
        await graphql.ready
    },
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

/** The open dialog, once its fade-in has finished. */
const dialog = async () => {
    const element = await within(document.body).findByRole("dialog")
    await waitFor(() => expect(element).toBeVisible())
    return within(element)
}

const calls = (name: string) => graphql.calls.filter((call) => call.name === name)

/** The row of the issue in a category, once the list shows it. */
const rowOf = async (view: Awaited<ReturnType<typeof dialog>>, category: string) => {
    const header = await view.findByRole("rowheader", {name: category})
    return within(header.closest("tr") as HTMLElement)
}

export const WithIssues: Story = {
    parameters: {widgets: ["HelpdeskIssues"]},
    play: async () => {
        const view = await dialog()
        await expect(view.getByRole("heading", {level: 2, name: "Helpdesk issues"})).toBeVisible()
        const open = await rowOf(view, "One-time code not received")
        await expect(open.getByText("HD-1042")).toBeVisible()
        await expect(open.getByText("Madrid")).toBeVisible()
        await expect(open.getByText("North")).toBeVisible()
        await expect(open.getByText("Open")).toBeVisible()
        // In the event's time zone.
        await expect(open.getByText("Jan 15, 2026, 7:40 PM")).toBeVisible()
        await expect(open.getByRole("button", {name: "Mark in progress"})).toBeVisible()
        await expect(open.getByRole("button", {name: "Mark resolved"})).toBeVisible()
        const resolved = await rowOf(view, "Question about the voting period")
        await expect(resolved.getByText("Jan 15, 2026, 1:30 AM")).toBeVisible()
        await expect(resolved.getByRole("button", {name: "Reopen"})).toBeVisible()
        expect(resolved.queryByRole("button", {name: "Mark resolved"})).toBeNull()
        await expect(view.getByText(/^Times are in /)).toBeVisible()
        // Asked as the role Hasura grants the helpdesk actions to.
        const [listed] = calls("MonitoringListHelpdeskIssues")
        expect(listed.headers).toEqual({"x-hasura-role": "monitoring-helpdesk-write"})
        expect(listed.variables).toEqual(
            expect.objectContaining({
                electionEventId: STORY_IDS.event,
                status: null,
                limit: 20,
                offset: 0,
            })
        )
    },
}

export const Empty: Story = {
    args: {issues: []},
    play: async () => {
        const view = await dialog()
        await expect(await view.findByText("No issues to show.")).toBeVisible()
        expect(view.queryByRole("table")).toBeNull()
    },
}

export const ListFailed: Story = {
    args: {failing: true},
    play: async () => {
        const view = await dialog()
        await expect(
            await view.findByText(
                "The issues could not be loaded. Something went wrong. Try again later."
            )
        ).toBeVisible()
        const asked = calls("MonitoringListHelpdeskIssues").length
        await userEvent.click(view.getByRole("button", {name: "Retry"}))
        await waitFor(() =>
            expect(calls("MonitoringListHelpdeskIssues").length).toBeGreaterThan(asked)
        )
    },
}

export const LogIssue: Story = {
    play: async () => {
        const view = await dialog()
        await rowOf(view, "One-time code not received")
        const submit = view.getByRole("button", {name: "Log issue"})
        // A category is required.
        await expect(submit).toBeDisabled()
        await userEvent.click(view.getByRole("combobox", {name: "Post"}))
        await userEvent.click(await within(document.body).findByRole("option", {name: "Paris"}))
        // The Post's region comes with it.
        await expect(view.getByRole("combobox", {name: "Region"})).toHaveTextContent("South")
        await userEvent.type(view.getByRole("textbox", {name: "Category"}), "Ballot not shown")
        await userEvent.type(view.getByRole("textbox", {name: "Reference"}), "HD-2001")
        await userEvent.click(submit)
        await expect(
            await view.findByText(
                "Saved. The dashboard's figures follow on the next count, within 30 seconds."
            )
        ).toBeVisible()
        const [recorded] = calls("MonitoringRecordHelpdeskIssues")
        expect(recorded.headers).toEqual({"x-hasura-role": "monitoring-helpdesk-write"})
        expect(recorded.variables).toEqual({
            electionEventId: STORY_IDS.event,
            issues: [
                {
                    category: "Ballot not shown",
                    status: EHelpdeskIssueStatus.OPEN,
                    post_id: POSTS.paris,
                    region: "south",
                    external_id: "HD-2001",
                },
            ],
        })
        // The list shows it, and the form is ready for the next one.
        const logged = await rowOf(view, "Ballot not shown")
        await expect(logged.getByText("HD-2001")).toBeVisible()
        await expect(view.getByRole("textbox", {name: "Category"})).toHaveValue("")
    },
}

export const LogRefused: Story = {
    args: {recordRefusal: "MONITORING_INVALID"},
    play: async () => {
        const view = await dialog()
        await userEvent.type(view.getByRole("textbox", {name: "Category"}), "Ballot not shown")
        await userEvent.click(view.getByRole("button", {name: "Log issue"}))
        await expect(
            await view.findByText(
                "Some of the issue's values are not accepted. The Post is not one of the event's."
            )
        ).toBeVisible()
        // What was typed stays, to be corrected.
        await expect(view.getByRole("textbox", {name: "Category"})).toHaveValue("Ballot not shown")
    },
}

export const ChangeStatus: Story = {
    play: async () => {
        const view = await dialog()
        const open = await rowOf(view, "One-time code not received")
        await userEvent.click(open.getByRole("button", {name: "Mark resolved"}))
        await waitFor(() =>
            expect(calls("MonitoringSetHelpdeskIssueStatus").at(-1)?.variables).toEqual({
                electionEventId: STORY_IDS.event,
                issueId: HELPDESK_ISSUES[0].id,
                status: EHelpdeskIssueStatus.RESOLVED,
            })
        )
        await expect(
            await view.findByText(
                "Saved. The dashboard's figures follow on the next count, within 30 seconds."
            )
        ).toBeVisible()
        // The list is asked again, and shows the issue resolved.
        await expect(await open.findByRole("button", {name: "Reopen"})).toBeVisible()
        await expect(open.getByText("Resolved")).toBeVisible()
    },
}

export const FilterPending: Story = {
    play: async () => {
        const view = await dialog()
        await rowOf(view, "Question about the voting period")
        await userEvent.click(
            within(view.getByRole("group", {name: "Show"})).getByRole("button", {name: "Pending"})
        )
        await waitFor(() =>
            expect(calls("MonitoringListHelpdeskIssues").at(-1)?.variables).toEqual(
                expect.objectContaining({status: "PENDING", offset: 0})
            )
        )
        await waitFor(() =>
            expect(
                view.queryByRole("rowheader", {name: "Question about the voting period"})
            ).toBeNull()
        )
        await expect(
            view.getByRole("rowheader", {name: "Password reset link expired"})
        ).toBeVisible()
    },
}

export const Paging: Story = {
    args: {issues: manyHelpdeskIssues()},
    play: async () => {
        const view = await dialog()
        await rowOf(view, "Issue 25")
        await expect(view.getByText("1–20 of 25")).toBeVisible()
        await userEvent.click(view.getByRole("button", {name: "Next page"}))
        await rowOf(view, "Issue 5")
        expect(calls("MonitoringListHelpdeskIssues").at(-1)?.variables).toEqual(
            expect.objectContaining({limit: 20, offset: 20})
        )
        await expect(view.getByText("21–25 of 25")).toBeVisible()
    },
}

/** On a Post's own dashboard, every issue logged is of that Post. */
export const PinnedPost: Story = {
    args: {pinnedPost: POSTS.madrid},
    play: async () => {
        const view = await dialog()
        const post = view.getByRole("combobox", {name: "Post"})
        await expect(post).toHaveTextContent("Madrid")
        await expect(post).toHaveAttribute("aria-disabled", "true")
        await expect(view.getByRole("combobox", {name: "Region"})).toHaveTextContent("North")
    },
}
