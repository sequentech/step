// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {atViewport} from "../../../../../test-support/storybook/viewport"
import {expectDashboardChartLayout} from "../__stories__/chartLayout"
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {RecordContextProvider} from "react-admin"
import {AdminStoryProvider, TENANT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS, electionRecord} from "@/__stories__/fixtures"
import {
    EStoryLocale,
    EStoryPermissions,
    readStoryGlobals,
    useStoryGlobals,
} from "../../../../../ui-essentials/.storybook/globals"
import {pending} from "../../../../../ui-essentials/.storybook/screens"
import DashboardElection from "./Dashboard"
import {
    ipAddressRows,
    statsDateRange,
    votersByChannel,
    votesPerDay,
} from "../__stories__/DashboardFixture"

interface Scenario {
    /** What the statistics query does. */
    stats: "records" | "loading" | "error"
    /** The Post's external_id; omitted keeps the shared fixture (no external_id). */
    externalId?: string | null
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

/** Display aliases differ per language so the count filter can't depend on the UI language. */
const translatedPresentation = (): ReturnType<typeof electionRecord>["presentation"] => ({
    ...electionRecord().presentation,
    i18n: {
        en: {name: "Canberra Post", alias: "Canberra"},
        es: {name: "Puesto de Canberra", alias: "Camberra"},
    },
})

function Fixture({externalId}: Pick<Scenario, "externalId">) {
    const {permissions, workflow} = useStoryGlobals()
    const record =
        externalId === undefined
            ? electionRecord(workflow)
            : electionRecord(workflow, {
                  external_id: externalId,
                  presentation: translatedPresentation(),
              })
    return (
        <AdminStoryProvider boundary={graphql} dataProvider={data.provider} role={permissions}>
            <RecordContextProvider value={record}>
                <DashboardElection />
            </RecordContextProvider>
        </AdminStoryProvider>
    )
}

const progressDefect = {
    expectedFailure: {
        reason: "The dashboard's loading spinner is a progressbar without an accessible name.",
        a11y: ["aria-progressbar-name"],
    },
}

const meta = {
    title: "Admin/Dashboard/Election/DashboardElection",
    component: DashboardElection,
    args: {stats: "records"},
    argTypes: {stats: {control: "inline-radio", options: ["records", "loading", "error"]}},
    beforeEach: async ({args}) => {
        data = resourceBoundary({ip_address: ipAddressRows()})
        graphql = graphqlBoundary(
            {
                GetElectionStats: () => {
                    if (args.stats === "loading") return pending()
                    if (args.stats === "error") throw new Error("Synthetic stats unavailable")
                    return {
                        data: {
                            stats: {
                                total_distinct_voters: 38,
                                total_areas: 2,
                                voters_by_channel: votersByChannel,
                                votes_per_day: votesPerDay,
                            },
                            users: {count: 1204},
                            election: [
                                {
                                    statistics: {
                                        num_emails_sent: 12,
                                        num_sms_sent: 3,
                                        num_whatsapp_sent: 40,
                                    },
                                },
                            ],
                        },
                    }
                },
            },
            {schema: true}
        )
        await graphql.ready
    },
    render: (args, {globals}) => (
        <Fixture key={JSON.stringify(globals)} externalId={args.externalId} />
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const statsCalls = () => graphql.calls.filter(({name}) => name === "GetElectionStats")

const card = (canvasElement: HTMLElement, label: string) =>
    within(canvasElement).getByText(label).parentElement as HTMLElement

export const Populated: Story = {
    play: async ({canvasElement, globals}) => {
        const canvas = within(canvasElement)
        const {permissions} = readStoryGlobals(globals)
        const eligible = await canvas.findByText("Eligible Voters")
        await expect(within(eligible.parentElement as HTMLElement).getByText("1,204")).toBeVisible()
        await expect(within(card(canvasElement, "Actual Voters")).getByText("38")).toBeVisible()
        await expect(within(card(canvasElement, "SMS sent")).getByText("3")).toBeVisible()
        await expect(
            within(card(canvasElement, "WhatsApp messages sent")).getByText("40")
        ).toBeVisible()
        expect(statsCalls()).toEqual([
            {
                name: "GetElectionStats",
                variables: {
                    tenantId: TENANT_ID,
                    electionEventId: STORY_IDS.event,
                    electionId: STORY_IDS.election,
                    // No external_id: the voter attribute falls back to the election id.
                    electionAlias: STORY_IDS.election,
                    ...statsDateRange(),
                    timeResolution: "day",
                    bucketCount: 7,
                },
                headers: {},
            },
        ])
        // Preset roles do not grant forensic access; default events do not retain networks.
        expect(canvas.queryByText("IP Addresses")).not.toBeInTheDocument()
        expect(data.calls.map(({args}) => args[0])).not.toContain("ip_address")
    },
}

const POST_EXTERNAL_ID = "center:1:context:POST:test"

const expectCountAlias = async (alias: string, display: string[]) => {
    await waitFor(() => expect(statsCalls()).toHaveLength(1))
    const sent = statsCalls()[0].variables.electionAlias
    expect(sent).toBe(alias)
    display.forEach((name) => expect(sent).not.toBe(name))
}

/** Voters carry the Post's external_id in `authorized-election-ids`; count by that. */
export const EligibleVotersByExternalId: Story = {
    args: {externalId: POST_EXTERNAL_ID},
    globals: {permissions: EStoryPermissions.ADMIN_LIGHT},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const eligible = await within(canvasElement).findByText("Eligible Voters")
        await expect(within(eligible.parentElement as HTMLElement).getByText("1,204")).toBeVisible()
        await expectCountAlias(POST_EXTERNAL_ID, ["Canberra", "Camberra"])
    },
}

/** The filter is the same whatever language the admin portal is shown in. */
export const EligibleVotersByExternalIdInSpanish: Story = {
    ...EligibleVotersByExternalId,
    globals: {permissions: EStoryPermissions.ADMIN_LIGHT, locale: EStoryLocale.SPANISH},
    play: async () => {
        await expectCountAlias(POST_EXTERNAL_ID, ["Canberra", "Camberra"])
    },
}

/** A blank external_id falls back to the election id, like the backend does. */
export const EligibleVotersBlankExternalId: Story = {
    args: {externalId: "   "},
    globals: {permissions: EStoryPermissions.ADMIN_LIGHT},
    parameters: {expectedFailure: null},
    play: async () => {
        await expectCountAlias(STORY_IDS.election, ["Canberra", "Camberra", "   ", ""])
    },
}

/** A null external_id falls back to the election id. */
export const EligibleVotersNullExternalId: Story = {
    ...EligibleVotersBlankExternalId,
    args: {externalId: null},
    play: async () => {
        await expectCountAlias(STORY_IDS.election, ["Canberra", "Camberra"])
    },
}

export const Loading: Story = {
    args: {stats: "loading"},
    parameters: progressDefect,
    play: async ({canvasElement}) => {
        await waitFor(() => expect(statsCalls()).toHaveLength(1))
        await expect(within(canvasElement).getByRole("progressbar")).toBeVisible()
        expect(within(canvasElement).queryByText("Eligible Voters")).not.toBeInTheDocument()
    },
}

export const StatsUnavailable: Story = {
    args: {stats: "error"},
    globals: {permissions: EStoryPermissions.ADMIN_LIGHT},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const eligible = await canvas.findByText("Eligible Voters")
        await expect(within(eligible.parentElement as HTMLElement).getByText("-")).toBeVisible()
        // The votes chart shows it has no data instead of loading forever.
        expect(canvas.queryByRole("progressbar")).toBeNull()
        const votes = canvas.getByText("Votes over time").closest(".MuiPaper-root") as HTMLElement
        await expect(within(votes).getByText("-")).toBeVisible()
    },
}

export const WithoutIpAddressPermission: Story = {
    globals: {permissions: EStoryPermissions.ADMIN_LIGHT},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        await within(canvasElement).findByText("Eligible Voters")
        expect(within(canvasElement).queryByText("IP Addresses")).not.toBeInTheDocument()
        expect(data.calls).toEqual([])
    },
}

export const ChangeTheTimeRange: Story = {
    globals: {permissions: EStoryPermissions.ADMIN_LIGHT},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("combobox", {name: "Time range"}))
        await userEvent.click(await within(document.body).findByRole("option", {name: "30d"}))
        await waitFor(() =>
            expect(statsCalls().at(-1)?.variables).toMatchObject({
                timeResolution: "day",
                bucketCount: 30,
            })
        )
    },
}

export const ResponsiveCharts: Story = {
    ...atViewport(1440),
    play: async ({canvasElement}) => {
        await expectDashboardChartLayout(canvasElement)
    },
}
export const ResponsiveChartsTablet: Story = {...ResponsiveCharts, ...atViewport(820)}
export const ResponsiveChartsPhone: Story = {...ResponsiveCharts, ...atViewport(390)}
