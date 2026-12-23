// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS} from "@/__stories__/fixtures"
import {EMonitoringCapability, type MonitoringRenderWidgetVariables} from "./types"
import {MonitoringProvider} from "./MonitoringProvider"
import {MonitoringDashboard} from "./MonitoringDashboard"
import {
    HELPDESK_OPERATIONS,
    MONITORING_SNAPSHOT,
    helpdeskHandlers,
    listDashboardsResponse,
    monitoringHandlers,
    refusal,
    turnoutByGroup,
    type MonitoringHandlerOptions,
} from "./__stories__/MonitoringFixture"

interface Scenario {
    configure: EMonitoringCapability
    helpdesk: EMonitoringCapability
    onEditDashboard: (dashboardId: string) => void
    options?: MonitoringHandlerOptions
    failing?: boolean
    /** Harvest's refusal of get-dashboard, as `extensions.code`. */
    refusal?: string
}

let graphql: ReturnType<typeof graphqlBoundary>

function Fixture({configure, helpdesk, onEditDashboard}: Scenario) {
    return (
        <AdminStoryProvider boundary={graphql}>
            <MonitoringProvider storageKey="monitoring:dashboard-story" actions={{onEditDashboard}}>
                <MonitoringDashboard
                    electionEventId={STORY_IDS.event}
                    dashboards={listDashboardsResponse().dashboards}
                    presetTitle={listDashboardsResponse().preset?.title}
                    configure={configure}
                    helpdesk={helpdesk}
                />
            </MonitoringProvider>
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Monitoring/MonitoringDashboard",
    component: MonitoringDashboard,
    args: {
        configure: EMonitoringCapability.DENIED,
        helpdesk: EMonitoringCapability.DENIED,
        onEditDashboard: fn(),
    },
    beforeEach: async ({args}) => {
        window.sessionStorage.clear()
        const handlers = {...monitoringHandlers(args.options), ...helpdeskHandlers()}
        graphql = graphqlBoundary(
            args.failing || args.refusal
                ? {
                      ...handlers,
                      MonitoringGetDashboard: () => {
                          if (!args.refusal) throw new Error("Synthetic monitoring outage")
                          return refusal(args.refusal)
                      },
                  }
                : handlers,
            {schema: true, unvalidated: HELPDESK_OPERATIONS}
        )
        await graphql.ready
    },
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const renders = () =>
    graphql.calls
        .filter(({name}) => name === "MonitoringRenderWidget")
        .map(({variables}) => variables as unknown as MonitoringRenderWidgetVariables)

export const Overview: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("COMELEC overseas voting")).toBeVisible()
        await expect(canvas.getByText("Dashboard preset")).toBeVisible()
        // The update's time in the event's zone, and how often it is asked for.
        await expect(canvas.getByText(/^Updated 8:00 PM\b.* · every 30 s$/)).toBeVisible()
        await expect(canvas.getByRole("combobox", {name: "Dashboard"})).toHaveTextContent(
            "Monitoring overview"
        )
        await expect(
            canvas.getByText("Turnout, Post status and activity at a glance.")
        ).toBeVisible()
        // What the figures are of and when, under the widgets, with the records they answer.
        await expect(
            canvas.getByText(
                /^All regions · All Posts · All countries · Data through Jan 15, 2026, 8:00 PM/
            )
        ).toBeVisible()
        await expect(canvas.getByText("SW-F-0247, SW-F-0279, SW-F-0365")).toBeVisible()
        await canvas.findByTitle("Poll status chart")
        // Widget titles sit under the dashboard's.
        await expect(
            canvas.getByRole("heading", {level: 2, name: "Monitoring overview"})
        ).toBeVisible()
        await expect(canvas.getByRole("heading", {level: 3, name: "Poll status"})).toBeVisible()
        // Counted by Step's own rules, and the card says so.
        await expect(
            await canvas.findByText(
                "Interim figures: detections are counted from sign-in events by Step's own rules until an attack detection feed is connected."
            )
        ).toBeVisible()
        expect(canvas.queryByText(/^Not connected/)).toBeNull()
        expect(canvas.queryByRole("button", {name: "Edit dashboard"})).toBeNull()
        expect(canvas.queryByRole("button", {name: "Helpdesk issues"})).toBeNull()
        // Five charts drawn from one snapshot.
        await waitFor(() => expect(renders()).toHaveLength(5))
        expect(new Set(renders().map(({snapshotRevision}) => snapshotRevision))).toEqual(
            new Set([MONITORING_SNAPSHOT.revision])
        )
    },
}

export const ScopeAppliesToWidgets: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByTitle("Poll status chart")
        await userEvent.click(canvas.getByRole("combobox", {name: "Region"}))
        await userEvent.click(await within(document.body).findByRole("option", {name: "North"}))
        await waitFor(() =>
            expect(renders().filter(({scope}) => scope.region === "north")).toHaveLength(5)
        )
    },
}

export const SwitchDashboard: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByTitle("Poll status chart")
        await userEvent.click(canvas.getByRole("combobox", {name: "Dashboard"}))
        await userEvent.click(
            await within(document.body).findByRole("option", {name: "Voted vs pre-enrolled"})
        )
        await expect(
            await canvas.findByRole("heading", {level: 2, name: "Voted vs pre-enrolled"})
        ).toBeVisible()
        // The section it is listed under, above its title.
        await expect(canvas.getByText("Voter turnout", {selector: "p"})).toBeVisible()
        await expect(canvas.getByText("SW-F-0260, SW-F-0372")).toBeVisible()
        expect(
            graphql.calls.filter(({name}) => name === "MonitoringGetDashboard").at(-1)?.variables
        ).toEqual(expect.objectContaining({dashboardId: "req-0260"}))
    },
}

export const RestrictedViewer: Story = {
    args: {options: {restricted: true}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByRole("combobox", {name: "Post"})).toHaveTextContent(
            "All authorized Posts"
        )
    },
}

/** The event's settings name who delivers the detection feed, and the notice says so. */
export const DetectionsOwnerFromSettings: Story = {
    args: {options: {detectionsOwner: "Story SOC"}},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByText(
                "Interim figures: detections are counted from sign-in events by Step's own rules until Story SOC's attack detection feed is connected."
            )
        ).toBeVisible()
    },
}

/** Someone who may log helpdesk issues opens them from the dashboard's actions. */
export const HelpdeskIssues: Story = {
    args: {helpdesk: EMonitoringCapability.GRANTED},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Helpdesk issues"}))
        const element = await within(document.body).findByRole("dialog")
        // Once its fade-in has finished.
        await waitFor(() => expect(element).toBeVisible())
        const dialog = within(element)
        await expect(dialog.getByRole("heading", {level: 2, name: "Helpdesk issues"})).toBeVisible()
        await expect(
            await dialog.findByRole("rowheader", {name: "One-time code not received"})
        ).toBeVisible()
        // Asked as the role Hasura grants the helpdesk actions to, for the dashboard's event.
        const listed = graphql.calls.find(({name}) => name === "MonitoringListHelpdeskIssues")
        expect(listed?.headers).toEqual({"x-hasura-role": "monitoring-helpdesk-write"})
        expect(listed?.variables).toEqual(
            expect.objectContaining({electionEventId: STORY_IDS.event, offset: 0})
        )
    },
}

export const Configurer: Story = {
    args: {configure: EMonitoringCapability.GRANTED},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Edit dashboard"}))
        await expect(args.onEditDashboard).toHaveBeenCalledWith("overview")
    },
}

export const InvalidWidget: Story = {
    args: {
        options: {
            widgets: {
                "turnout-summary": {
                    id: "turnout-summary",
                    title: 5,
                    source: "voter_turnout",
                    chart: {},
                },
                [turnoutByGroup.id]: turnoutByGroup,
            },
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByTitle("Turnout by group chart")).toBeVisible()
        await expect(canvas.getAllByText("This widget cannot be shown").length).toBeGreaterThan(0)
    },
}

export const DashboardFailed: Story = {
    args: {failing: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText("The monitoring dashboard could not be loaded.")
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Retry"})).toBeVisible()
    },
}

export const DashboardNotFound: Story = {
    args: {refusal: "MONITORING_NOT_FOUND"},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByText(
                /could not be loaded\. This dashboard or widget is no longer configured\./
            )
        ).toBeVisible()
    },
}

export const ExportDashboardWithEachWidgetsPicks: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await canvas.findByTitle("Turnout by group chart")
        await userEvent.click(canvas.getByRole("combobox", {name: "Breakdown"}))
        await userEvent.click(await within(document.body).findByRole("option", {name: "Sex"}))
        await userEvent.click(canvas.getByRole("button", {name: "Export"}))
        const dialog = within(await within(document.body).findByRole("dialog"))
        await userEvent.click(dialog.getByRole("button", {name: "Export"}))
        await waitFor(() =>
            expect(graphql.calls.some(({name}) => name === "MonitoringExport")).toBe(true)
        )
        const exported = graphql.calls.find(({name}) => name === "MonitoringExport")!
        expect(exported.variables).toEqual(
            expect.objectContaining({
                widgetId: null,
                selectorValues: {},
                widgetSelectorValues: {
                    "turnout-summary": {},
                    "turnout-by-group": {breakdown: "sex", measure: "voted_pre"},
                    "voting-activity": {grain: "day"},
                    "poll-status": {},
                    "attack-detections": {},
                },
            })
        )
    },
}
