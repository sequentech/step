// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {atViewport} from "../../../../test-support/storybook/viewport"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {
    RecordContextProvider,
    ResourceContextProvider,
    ShowBase,
    type GetListParams,
} from "react-admin"
import {
    EElectionEventLockedDown,
    ENetworkDataPolicy,
    EVoterCertificatePolicy,
    i18n,
    initCore,
    type IElectionEventPresentation,
} from "@sequentech/ui-core"
import {
    AdminStoryProvider,
    EVENT_ID,
    TENANT_ID,
    graphqlBoundary,
} from "@/__stories__/AdminStoryProvider"
import {areaRecords, eventPresentation, eventRecord} from "@/__stories__/fixtures"
import {APPROVAL_ATTRIBUTES, applications} from "@/resources/Approvals/__stories__/ApprovalsFixture"
import {
    ADMIN_ID,
    withServiceFilters,
} from "@/resources/Approvals/__stories__/ApprovalsScreenFixture"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {ElectionEventTabs} from "./ElectionEventTabs"
import {
    answerOrPending,
    paramsOf,
    readsOf,
    recordsOrPending,
} from "./__stories__/ElectionEventFixture"
import {logsFilterSearch} from "@/components/logs/messagingLogFilters"
import {voterLinkSearch} from "@/resources/User/voterLink"
import {EMessageChannel} from "@/types/messaging"
import {IPermissions} from "@/types/keycloak"
import {jsonEditorDefects} from "./__stories__/IvrFixture"
import {
    legacyMonitoring,
    monitoringHandlers,
    EMonitoringListScenario,
} from "@/components/monitoring/__stories__/MonitoringFixture"
import {EStoryPermissions, useStoryGlobals} from "../../../../ui-essentials/.storybook/globals"
import {SigningProvider} from "@/components/signing/SigningProvider"
import {idleSigningApi} from "./Signatures/__stories__/SignaturesFixture"
// The tabs load their widgets lazily, and a cold dev server can take longer to
// serve one than a story may wait: load them with the stories instead.
import "@/components/dashboard/election-event/Dashboard"
import "@/components/monitoring/MonitoringDashboardTab"
import "./EditElectionEventData"
import "./EditElectionEventTextData"
import "./EditElectionEventUsers"
import "./EditElectionEventAreas"
import "./EditElectionEventKeys"
import "./Signatures/EditElectionEventSignatures"
import "./EditElectionEventCAs"
import "./EditElectionEventIvr"
import "./EditElectionEventTally"
import "../TallySheetImport/TallySheetImports"
import "@/resources/Publish/Publish"
import "./ElectoralLog"
import "./EditElectionEventTasks"
import "./EditElectionEventScheduledEvents"
import "./EditElectionEventApprovals"
import "../Reports/EditReportsTab"

interface Scenario {
    dashboard?: "records"
    networkPolicy?: ENetworkDataPolicy
    monitoring?: EMonitoringListScenario
    /** Whether the event is locked down, which hides its editing tabs. */
    lockedDown: boolean
    /** Whether the event has no record yet. */
    loading: boolean
    /**
     * Whether the tabs get the event from a record context instead of the
     * route's query, so its edit forms find no cached record.
     */
    uncached?: boolean
    /** Replaces the permissions global's roles, for a story about one permission. */
    roles?: string[]
    lockdownTiming?: "scheduled" | "unscheduled"
    readinessResult?: "pass" | "fail"
    /** Whether the event has enrollments to approve. */
    approvals?: boolean
}

let graphql: ReturnType<typeof graphqlBoundary>
const signingApi = idleSigningApi()
let data: ReturnType<typeof recordsOrPending>

/** An event with telephone voting and voter certificates, which show the IVR and CA tabs. */
const tabsEvent = (lockedDown: boolean, networkPolicy?: ENetworkDataPolicy) => {
    const presentation: IElectionEventPresentation = {
        ...eventPresentation,
        network_data_policy: networkPolicy,
        timezones: {primary: "Asia/Manila", configured: ["Asia/Manila"]},
        voter_certificate_policy: EVoterCertificatePolicy.ENABLED,
        locked_down: lockedDown
            ? EElectionEventLockedDown.LOCKED_DOWN
            : EElectionEventLockedDown.NOT_LOCKED_DOWN,
    }
    return eventRecord(undefined, {
        presentation,
        voting_channels: {online: true, kiosk: false, early_voting: false, telephone: true},
    })
}

function Fixture({uncached, roles, approvals}: Pick<Scenario, "uncached" | "roles" | "approvals">) {
    const {permissions, tenant} = useStoryGlobals()
    return (
        <AdminStoryProvider
            boundary={graphql}
            dataProvider={approvals ? withServiceFilters(data.provider) : data.provider}
            role={permissions}
            roles={roles}
            tenant={tenant}
            auth={approvals ? {userId: ADMIN_ID} : undefined}
        >
            {/* The portal mounts the signing widget around every screen. */}
            <SigningProvider api={signingApi}>
                {/* As in the event's route, whose cached record the tabs' edit forms reuse. */}
                <ResourceContextProvider value="sequent_backend_election_event">
                    {uncached ? (
                        <RecordContextProvider value={tabsEvent(false)}>
                            <ElectionEventTabs />
                        </RecordContextProvider>
                    ) : (
                        <ShowBase>
                            <ElectionEventTabs />
                        </ShowBase>
                    )}
                </ResourceContextProvider>
            </SigningProvider>
        </AdminStoryProvider>
    )
}

// Every tab's widget has its own section: its reads stay loading here, and
// each story asserts that the selected tab mounts that widget.
const meta = {
    title: "Admin/Election event/ElectionEventTabs",
    component: ElectionEventTabs,
    args: {lockedDown: false, loading: false},
    globals: {permissions: EStoryPermissions.ADMIN},
    parameters: {
        router: {
            path: "/sequent_backend_election_event/:id/*",
            initialEntries: [`/sequent_backend_election_event/${EVENT_ID}`],
        },
    },
    beforeEach: async ({args}) => {
        data = recordsOrPending(
            args.loading || args.uncached
                ? {}
                : {
                      sequent_backend_election_event: [
                          tabsEvent(args.lockedDown, args.networkPolicy),
                      ],
                      ip_address: [],
                      ...(args.approvals
                          ? {
                                sequent_backend_applications: applications(),
                                sequent_backend_area: areaRecords(),
                            }
                          : {}),
                      ...(args.dashboard ? {sequent_backend_tally_session: []} : {}),
                      ...(args.lockdownTiming
                          ? {
                                electoral_log: [
                                    // A repeated start must not move the beginning of lockdown.
                                    {
                                        id: 2,
                                        statement_kind: "LockdownChanged",
                                        statement_timestamp: 1839981600,
                                        message: JSON.stringify({
                                            statement: {
                                                body: {
                                                    LockdownChanged: {
                                                        details_json: JSON.stringify({
                                                            locked_down: true,
                                                            previous: true,
                                                        }),
                                                    },
                                                },
                                            },
                                        }),
                                    },
                                    {
                                        id: 1,
                                        statement_kind: "LockdownChanged",
                                        statement_timestamp: 1839974400,
                                        message: JSON.stringify({
                                            statement: {
                                                body: {
                                                    LockdownChanged: {
                                                        details_json: JSON.stringify({
                                                            locked_down: true,
                                                            previous: false,
                                                        }),
                                                    },
                                                },
                                            },
                                        }),
                                    },
                                ],
                                sequent_backend_scheduled_event: [
                                    ...[
                                        {
                                            id: "completed-end",
                                            stopped_at: "2028-04-01T00:00:00Z",
                                            archived_at: null,
                                        },
                                        {
                                            id: "archived-end",
                                            stopped_at: null,
                                            archived_at: "2028-04-01T00:00:00Z",
                                        },
                                        ...(args.lockdownTiming === "scheduled"
                                            ? [
                                                  {
                                                      id: "end-lockdown",
                                                      stopped_at: null,
                                                      archived_at: null,
                                                  },
                                              ]
                                            : []),
                                    ].map((row) => ({
                                        ...row,
                                        tenant_id: TENANT_ID,
                                        election_event_id: EVENT_ID,
                                        event_processor: "END_LOCKDOWN_PERIOD",
                                        cron_config: {
                                            scheduled_date:
                                                row.id === "end-lockdown"
                                                    ? "2028-05-08T00:00:00Z"
                                                    : "2028-04-01T00:00:00Z",
                                        },
                                    })),
                                ],
                            }
                          : {}),
                  }
        )
        graphql = graphqlBoundary(
            answerOrPending({
                ...monitoringHandlers({list: args.monitoring ?? EMonitoringListScenario.LEGACY}),
                ...(args.approvals
                    ? {
                          getUserProfileAttributes: () => ({
                              data: {get_user_profile_attributes: APPROVAL_ATTRIBUTES},
                          }),
                      }
                    : {}),
                ...(args.dashboard
                    ? {
                          GetElectionEventStats: () => ({
                              data: {
                                  stats: {
                                      total_eligible_voters: 1204,
                                      total_distinct_voters: 38,
                                      total_areas: 2,
                                      total_elections: 1,
                                      voters_by_channel: [],
                                      votes_per_day: [],
                                  },
                                  election_event: [
                                      {statistics: {num_emails_sent: 12, num_sms_sent: 3}},
                                  ],
                              },
                          }),
                          ListKeysCeremony: () => ({
                              data: {
                                  list_keys_ceremony: {items: [], total: {aggregate: {count: 0}}},
                              },
                          }),
                      }
                    : {}),
                ...(args.readinessResult
                    ? {
                          GetReadinessEvents: () => ({
                              data: {
                                  sequent_backend_election_event: [
                                      {
                                          id: "33333333-3333-4333-8333-333333333333",
                                          presentation: {i18n: {en: {name: "Archived FTL"}}},
                                          is_archived: true,
                                      },
                                  ],
                              },
                          }),
                          // Every election is within the admin's permission labels.
                          ReadinessPreflight: () => ({
                              data: {
                                  readiness_check: {
                                      preflight: true,
                                      roles: {official: null, tested: null},
                                      unreachable: [],
                                  },
                              },
                          }),
                          ReadinessCheck: () => ({
                              data: {
                                  readiness_check: {
                                      passed: args.readinessResult === "pass",
                                      checked_at: "2028-04-22T00:00:00Z",
                                      checks: [
                                          "configuration",
                                          "certified_voters",
                                          "official_zero",
                                          "tested_finished",
                                      ].map((kind) => ({
                                          kind,
                                          passed:
                                              args.readinessResult === "pass" ||
                                              kind !== "certified_voters",
                                          message: "Readiness evidence",
                                      })),
                                      evidence: {
                                          official: {event_id: EVENT_ID},
                                          tested: {
                                              event_id: "33333333-3333-4333-8333-333333333333",
                                          },
                                      },
                                      log_entry_id:
                                          args.readinessResult === "pass"
                                              ? "lockdown-readiness-entry"
                                              : null,
                                  },
                              },
                          }),
                      }
                    : {}),
            }),
            {
                schema: true,
                // The header's list for signers: the schema has no signing types yet.
                unvalidated: [
                    "SigningWaitingRequests",
                    "SigningEventInfo",
                    "GetMessagingCallbackStatus",
                    "GetEventMessagingConfigAuthor",
                ],
            }
        )
        // The dashboard builds the voting portal addresses with sequent-core.
        await Promise.all([graphql.ready, initCore()])
    },
    render: (args, {globals}) => (
        <Fixture
            key={JSON.stringify(globals)}
            uncached={args.uncached}
            roles={args.roles}
            approvals={args.approvals}
        />
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const ADMIN_TABS = [
    "Dashboard",
    "Data",
    "IVR",
    "Localization",
    "Voters",
    "Messaging",
    "Areas",
    "Keys",
    "Signatures",
    "Certificates",
    "Tally",
    "Tally sheet imports",
    "Publish",
    "Tasks",
    "Logs",
    "Scheduled Events",
    "Reports",
    "Approvals",
]

/** The tabs load their widgets lazily, which a cold dev server serves slowly. */
const LAZY_LOAD_MS = 10_000

/** A widget's loading spinner is a progressbar without an accessible name. */
const spinnerDefects = (widget: string) => ({
    expectedFailure: {
        reason: `${widget}'s loading spinner is a progressbar without an accessible name.`,
        a11y: ["aria-progressbar-name"],
    },
})

/** The dashboard shows its spinner while the event's stats load. */
async function dashboardLoads(canvasElement: HTMLElement) {
    await waitFor(
        () => expect(graphql.calls.map((call) => call.name)).toContain("GetElectionEventStats"),
        {timeout: LAZY_LOAD_MS}
    )
    await expect(await within(canvasElement).findByRole("progressbar")).toBeVisible()
}

const tabNames = async (canvasElement: HTMLElement) => {
    await within(canvasElement).findAllByRole("tab")
    return within(canvasElement)
        .getAllByRole("tab")
        .map((tab) => tab.textContent)
}

/** Selects the tab and waits for its lazily loaded widget to replace the fallback. */
async function openTab(canvasElement: HTMLElement, name: string) {
    const tab = await within(canvasElement).findByRole("tab", {name})
    await userEvent.click(tab)
    await waitFor(() => expect(tab).toHaveAttribute("aria-selected", "true"))
    await waitFor(
        () => expect(within(canvasElement).queryByText(/^Loading .*\.\.\.$/)).toBeNull(),
        {timeout: LAZY_LOAD_MS}
    )
}

interface TabContent {
    /**
     * Text the tab's widget shows while its reads are pending. A translation is a function, so it
     * is read in the story's language when the story plays, not in whichever language the browser
     * had when this file was imported.
     */
    text?: string | RegExp | (() => string)
    /** Data provider reads ("method resource") the widget starts. */
    reads?: string[]
    /** GraphQL operations the widget starts. */
    operations?: string[]
}

const tabPlay =
    (name: string, {text, reads = [], operations = []}: TabContent): Story["play"] =>
    async ({canvasElement}) => {
        await openTab(canvasElement, name)
        if (text) {
            const shown = typeof text === "function" ? text() : text
            await expect(await within(canvasElement).findByText(shown)).toBeVisible()
        }
        await waitFor(() => {
            expect(readsOf(data)).toEqual(expect.arrayContaining(reads))
            expect(graphql.calls.map((call) => call.name)).toEqual(
                expect.arrayContaining(operations)
            )
        })
    }

export const Populated: Story = {
    parameters: spinnerDefects("The election event dashboard"),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Council")).toBeVisible()
        expect(await tabNames(canvasElement)).toEqual(ADMIN_TABS)
        expect(canvas.queryByRole("status", {name: "Lockdown Status"})).toBeNull()
        await expect(canvas.getByRole("tab", {name: "Dashboard"})).toHaveAttribute(
            "aria-selected",
            "true"
        )
        await dashboardLoads(canvasElement)
    },
}

export const LoadingRecord: Story = {
    args: {loading: true},
    parameters: {...spinnerDefects("ElectionEventTabs"), widgets: []},
    play: async ({canvasElement}) => {
        await expect(await within(canvasElement).findByRole("progressbar")).toBeVisible()
        expect(within(canvasElement).queryByRole("tab")).toBeNull()
        expect(graphql.calls).toEqual([])
        expect(readsOf(data)).toEqual(["getOne sequent_backend_election_event"])
    },
}

export const LockedDownEvent: Story = {
    args: {lockedDown: true},
    parameters: spinnerDefects("The election event dashboard"),
    play: async ({canvasElement}) => {
        // Lockdown freezes the setup only (meta#15671): texts, areas, messaging and Publish go.
        expect(await tabNames(canvasElement)).toEqual([
            "Dashboard",
            "Data",
            "IVR",
            "Voters",
            "Keys",
            "Signatures",
            "Certificates",
            "Tally",
            "Tally sheet imports",
            "Tasks",
            "Logs",
            "Scheduled Events",
            "Reports",
            "Approvals",
        ])
        await dashboardLoads(canvasElement)
        const canvas = within(canvasElement)
        const banner = canvas.getByRole("status", {name: "Lockdown Status"})
        expect(banner).toHaveTextContent("Setup locked")
        expect(banner).toHaveTextContent(
            "Hidden during lockdown: areas, texts, messaging and the Publish tab."
        )
        expect(banner).not.toHaveTextContent("Setup locked since")
        expect(banner).not.toHaveTextContent("No end scheduled.")
        expect(banner).toBeVisible()
        await openTab(canvasElement, "Logs")
        expect(banner).toBeVisible()
        await openTab(canvasElement, "Dashboard")
        await dashboardLoads(canvasElement)
    },
}

export const LockdownWithScheduledEnd: Story = {
    args: {lockedDown: true, lockdownTiming: "scheduled"},
    parameters: spinnerDefects("The election event dashboard"),
    play: async ({canvasElement}) => {
        await dashboardLoads(canvasElement)
        const banner = within(canvasElement).getByRole("status", {name: "Lockdown Status"})
        await waitFor(() => expect(banner).toHaveTextContent("Setup locked since"))
        expect(banner).toHaveTextContent("Apr 22, 2028, 08:00")
        expect(banner).toHaveTextContent("Ends May 08, 2028, 08:00")
        expect(banner).toHaveTextContent("PhST")
    },
}

export const LockdownWithoutScheduledEnd: Story = {
    args: {lockedDown: true, lockdownTiming: "unscheduled"},
    parameters: spinnerDefects("The election event dashboard"),
    play: async ({canvasElement}) => {
        await dashboardLoads(canvasElement)
        const banner = within(canvasElement).getByRole("status", {name: "Lockdown Status"})
        await waitFor(() => expect(banner).toHaveTextContent("No end scheduled."))
        expect(banner).toHaveTextContent("Setup locked since Apr 22, 2028, 08:00")
    },
}

export const LockdownWithoutTimingPermissions: Story = {
    args: {lockedDown: true, roles: [IPermissions.ADMIN_DASHBOARD_VIEW]},
    parameters: spinnerDefects("The election event dashboard"),
    play: async ({canvasElement}) => {
        await dashboardLoads(canvasElement)
        const banner = within(canvasElement).getByRole("status", {name: "Lockdown Status"})
        expect(banner).toHaveTextContent("Setup locked")
        expect(banner).not.toHaveTextContent("Setup locked since")
        expect(banner).not.toHaveTextContent("No end scheduled.")
        expect(readsOf(data)).not.toContain("getList electoral_log")
        expect(readsOf(data)).not.toContain("getList sequent_backend_scheduled_event")
    },
}

export const TrusteeTabs: Story = {
    globals: {permissions: EStoryPermissions.TRUSTEE},
    parameters: {widgets: ["KeysTab"]},
    play: async ({canvasElement}) => {
        expect(await tabNames(canvasElement)).toEqual(["Keys", "Tally"])
    },
}

export const WithoutPermissions: Story = {
    globals: {permissions: EStoryPermissions.NONE},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        await expect(await within(canvasElement).findByText("Council")).toBeVisible()
        expect(within(canvasElement).queryByRole("tab")).toBeNull()
        expect(graphql.calls).toEqual([])
        expect(readsOf(data)).toEqual(["getOne sequent_backend_election_event"])
    },
}

export const TallySheetImportLink: Story = {
    parameters: {
        router: {
            path: "/sequent_backend_election_event/:id/*",
            initialEntries: [
                `/sequent_backend_election_event/${EVENT_ID}?tabId=tally-sheet-imports`,
            ],
        },
        widgets: ["TallySheetImportsTab"],
    },
    play: async ({canvasElement}) => {
        const tab = await within(canvasElement).findByRole("tab", {name: "Tally sheet imports"})
        await waitFor(() => expect(tab).toHaveAttribute("aria-selected", "true"))
    },
}

/**
 * Publish's re-authentication returns with `tabId=publish`: the tab is found by
 * id, not position, with the IVR, Signatures and CAs tabs before it.
 */
export const PublishLinkedById: Story = {
    parameters: {
        router: {
            path: "/sequent_backend_election_event/:id/*",
            initialEntries: [`/sequent_backend_election_event/${EVENT_ID}?tabId=publish`],
        },
        widgets: ["ElectionEventTabsContent"],
    },
    play: async ({canvasElement}) => {
        const names = await tabNames(canvasElement)
        expect(names).toEqual(expect.arrayContaining(["IVR", "Signatures", "Certificates"]))
        const tab = await within(canvasElement).findByRole("tab", {name: "Publish"})
        await waitFor(() => expect(tab).toHaveAttribute("aria-selected", "true"))
    },
}

/**
 * The generated schema has no signing tables or actions yet: stories that open
 * the Signatures tab answer without validating its operations against it.
 */
const withoutSchema: Pick<Story, "beforeEach"> = {
    beforeEach: () => {
        graphql = graphqlBoundary(answerOrPending(legacyMonitoring()))
    },
}

export const Data: Story = {
    // The Voting lifecycle section's snapshot query isn't in the generated schema yet.
    ...withoutSchema,
    parameters: {widgets: []},
    play: tabPlay("Data", {reads: ["getList sequent_backend_election"]}),
}

export const DataWhileTheEventLoads: Story = {
    args: {uncached: true},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        await openTab(canvasElement, "Data")
        await expect(
            await within(canvasElement).findByRole("progressbar", {name: i18n.t("loading")})
        ).toBeVisible()
        expect(readsOf(data)).toContain("getOne sequent_backend_election_event")
    },
}

export const Ivr: Story = {
    parameters: {...jsonEditorDefects, widgets: ["IvrTab"]},
    play: tabPlay("IVR", {text: /^Configure the IVR flow and its properties below/}),
}

export const Localization: Story = {
    parameters: {
        expectedFailure: {
            reason: "The translation rows' edit and delete icon buttons have no accessible name.",
            a11y: ["button-name"],
        },
        widgets: ["LocalizationTab"],
    },
    play: tabPlay("Localization", {}),
}

export const Voters: Story = {
    parameters: {widgets: ["VotersTab"]},
    play: tabPlay("Voters", {
        text: "Ext. voters sync",
        reads: ["getList user"],
        operations: ["GetUserProfileConfiguration"],
    }),
}

/** The filter of the Voters list's latest read. */
const latestVotersFilter = () => {
    const reads = data.calls.filter((call) => call.method === "getList" && call.args[0] === "user")
    return (reads[reads.length - 1]?.args[1] as GetListParams | undefined)?.filter
}

/** An approved enrollment links to its voter: the Voters tab opens filtered to them. */
export const VoterLinkedByUsername: Story = {
    parameters: {
        router: {
            path: "/sequent_backend_election_event/:id/*",
            initialEntries: [
                `/sequent_backend_election_event/${EVENT_ID}${voterLinkSearch("alice.example")}`,
            ],
        },
        widgets: ["VotersTab"],
    },
    play: async ({canvasElement}) => {
        const tab = await within(canvasElement).findByRole("tab", {name: "Voters"})
        await waitFor(() => expect(tab).toHaveAttribute("aria-selected", "true"))
        await waitFor(
            () => expect(latestVotersFilter()).toMatchObject({username: {IsLike: "alice.example"}}),
            {timeout: LAZY_LOAD_MS}
        )
    },
}

export const Messaging: Story = {
    parameters: {widgets: ["MessagingTab"]},
    // The messaging operations are not in the generated schema yet.
    beforeEach: async () => {
        graphql = graphqlBoundary(answerOrPending())
    },
    play: tabPlay("Messaging", {
        text: /^The channels voters of this event can choose for codes and notices/,
        reads: ["getList sequent_backend_election"],
        operations: ["GetMessagingAccounts", "GetEventMessagingConfig", "GetMessagingEventStats"],
    }),
}

export const Areas: Story = {
    parameters: {widgets: ["AreasTab"]},
    play: tabPlay("Areas", {
        text: "Upsert Areas",
        reads: ["getList sequent_backend_area"],
    }),
}

export const Keys: Story = {
    parameters: {widgets: ["KeysTab"]},
    play: tabPlay("Keys", {
        reads: ["getList sequent_backend_keys_ceremony"],
        operations: ["TrusteeNames"],
    }),
}

export const Signatures: Story = {
    ...withoutSchema,
    parameters: {widgets: ["SignaturesTab"]},
    play: tabPlay("Signatures", {
        text: () => i18n.t("signing.tab.intro"),
        operations: ["GetSigningRules", "GetSigningRuleCapacities"],
    }),
}

export const SignaturesNeedAReadPermission: Story = {
    args: {roles: ["election-event-signatures-tab", "election-event-logs-tab"]},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        expect(await tabNames(canvasElement)).toEqual(["Logs"])
    },
}

export const SignaturesWithOneReadPermission: Story = {
    ...withoutSchema,
    args: {
        roles: [
            "election-event-signatures-tab",
            "signing-requests-read",
            "election-event-logs-tab",
        ],
    },
    parameters: {widgets: ["SignaturesTab"]},
    play: async ({canvasElement}) => {
        const [eventTabs] = await within(canvasElement).findAllByRole("tablist")
        await waitFor(() =>
            expect(
                within(eventTabs)
                    .getAllByRole("tab")
                    .map((tab) => tab.textContent)
            ).toEqual(["Signatures", "Logs"])
        )
        // Only the sub-tab of the permission the role holds.
        await expect(
            await within(canvasElement).findByRole("tab", {name: i18n.t("signing.tab.requests")})
        ).toBeVisible()
    },
}

/**
 * A signer without the Signatures tab (an SBEI) reaches the requests waiting
 * for their signature from the app header; the page itself keeps just its tabs.
 */
export const SignerWithoutTheSignaturesTab: Story = {
    args: {roles: ["sign-close-voting", "election-event-logs-tab"]},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        expect(await tabNames(canvasElement)).toEqual(["Logs"])
        expect(
            within(canvasElement).queryByRole("button", {
                name: i18n.t("signing.waiting.buttonCount", {count: 0}),
            })
        ).toBeNull()
        expect(graphql.calls.filter(({name}) => name === "SigningWaitingRequests")).toEqual([])
    },
}

export const Certificates: Story = {
    parameters: {widgets: ["CAsTab"]},
    play: tabPlay("Certificates", {
        text: /^Certificate Authorities \(CAs\) trusted for this election event/,
        reads: ["getList sequent_backend_certificate_authority"],
    }),
}

export const Tally: Story = {
    parameters: {widgets: ["TallyTab"]},
    play: tabPlay("Tally", {
        text: "Election Event Tally",
        reads: ["getList sequent_backend_tally_session"],
    }),
}

export const TallySheetImports: Story = {
    parameters: {widgets: ["TallySheetImportsTab"]},
    play: tabPlay("Tally sheet imports", {
        text: "Import tally sheets",
        reads: ["getList sequent_backend_tally_sheet_import"],
    }),
}

/** "Lock down now", which the event's Publish tab holds (meta#15804). */
const lockdownNow = () => String(i18n.t("electionEventScreen.field.lockdownState.now.start"))

/** Lock down now sits on the Publish toolbar, no longer above the tabs (meta#15804). */
export const Publish: Story = {
    parameters: {widgets: ["ElectionEventTabsContent"]},
    play: async (context) => {
        const canvas = within(context.canvasElement)
        await expect(await canvas.findByRole("tab", {name: "Publish"})).toBeVisible()
        expect(canvas.queryByRole("button", {name: lockdownNow()})).toBeNull()
        await tabPlay("Publish", {
            text: "Publish History",
            reads: ["getList sequent_backend_ballot_publication"],
        })?.(context)
        const [button, ...others] = await canvas.findAllByRole("button", {name: lockdownNow()})
        expect(others).toEqual([])
        expect(button.closest(".list-actions")).not.toBeNull()
    },
}

/**
 * A user who may schedule the event but has no Publish tab keeps Lock down now
 * there, alone: no publication is read (meta#15804).
 */
export const LockdownOnlyForASchedulerWithoutPublishTab: Story = {
    args: {roles: [IPermissions.SCHEDULED_EVENT_WRITE, IPermissions.ELECTION_EVENT_LOGS_TAB]},
    parameters: {widgets: ["ElectionEventTabsContent"]},
    play: async ({canvasElement}) => {
        expect(await tabNames(canvasElement)).toEqual(["Publish", "Logs"])
        await openTab(canvasElement, "Publish")
        const canvas = within(canvasElement)
        const [button, ...others] = await canvas.findAllByRole("button", {name: lockdownNow()})
        expect(others).toEqual([])
        const actions = button.closest<HTMLElement>(".publish-event-actions")
        expect(actions).not.toBeNull()
        expect(within(actions as HTMLElement).getAllByRole("button")).toEqual([button])
        expect(canvas.queryByText("Publish History")).toBeNull()
        expect(readsOf(data)).not.toContain("getList sequent_backend_ballot_publication")
        expect(graphql.calls.filter(({name}) => name === "ManageElectionDates")).toEqual([])
    },
}

export const Tasks: Story = {
    parameters: {widgets: ["TasksTab"]},
    play: tabPlay("Tasks", {
        text: "Tasks Execution",
        reads: ["getList sequent_backend_tasks_execution"],
    }),
}

export const Logs: Story = {
    parameters: {widgets: ["LogsTab"]},
    play: tabPlay("Logs", {
        text: "Everything done in this election event. Sign-ins and changes outside it are in Settings > Logs.",
        reads: ["getList electoral_log"],
    }),
}

/**
 * The event tab's Failed count links here: Logs opens filtered to the
 * channel's failed messages, and the list's first read already carries the
 * filter (it isn't wiped when the list mounts).
 */
export const FailedMessagesLinkedFromMessaging: Story = {
    parameters: {
        router: {
            path: "/sequent_backend_election_event/:id/*",
            initialEntries: [
                `/sequent_backend_election_event/${EVENT_ID}${logsFilterSearch(EMessageChannel.SMS)}`,
            ],
        },
        widgets: ["LogsTab"],
    },
    play: async ({canvasElement}) => {
        const tab = await within(canvasElement).findByRole("tab", {name: "Logs"})
        await waitFor(() => expect(tab).toHaveAttribute("aria-selected", "true"))
        await waitFor(() => expect(readsOf(data)).toContain("getList electoral_log"), {
            timeout: LAZY_LOAD_MS,
        })
        const params = paramsOf(data, "getList", "electoral_log") as {
            filter?: Record<string, unknown>
        }
        expect(params.filter).toMatchObject({
            statement_kind: "SendCommunications",
            channel: EMessageChannel.SMS,
            outcome: "FAILED",
        })
    },
}

/** With messaging-config-write alone, the tab shows and says reading needs the read role. */
export const MessagingForAWriteOnlyUser: Story = {
    args: {roles: [IPermissions.MESSAGING_CONFIG_WRITE]},
    parameters: {widgets: ["MessagingTab"]},
    play: async ({canvasElement}) => {
        expect(await tabNames(canvasElement)).toContain("Messaging")
        await openTab(canvasElement, "Messaging")
        await expect(
            await within(canvasElement).findByText(
                "Reading these settings needs the messaging-config-read permission."
            )
        ).toBeVisible()
    },
}

export const ScheduledEvents: Story = {
    parameters: {widgets: ["EventsTab"]},
    play: tabPlay("Scheduled Events", {
        reads: ["getList sequent_backend_scheduled_event"],
    }),
}

export const Reports: Story = {
    parameters: {...spinnerDefects("ListReports"), widgets: ["ReportsTab"]},
    play: tabPlay("Reports", {reads: ["getList sequent_backend_template"]}),
}

export const Approvals: Story = {
    parameters: {widgets: ["ApprovalsTab"]},
    play: tabPlay("Approvals", {
        operations: ["getUserProfileAttributes"],
    }),
}

export const ApprovalsKeepTheirFilters: Story = {
    args: {approvals: true},
    parameters: {widgets: ["ApprovalsTab"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const lastApplicationsRead = () =>
            data.calls
                .filter(
                    ({method, args}) =>
                        method === "getList" && args[0] === "sequent_backend_applications"
                )
                .at(-1)?.args[1] as {filter: unknown} | undefined
        await openTab(canvasElement, "Approvals")
        await canvas.findByRole("row", {name: /Alice Example/}, {timeout: LAZY_LOAD_MS})
        await userEvent.click(canvas.getByRole("combobox", {name: "Status"}))
        await userEvent.click(await within(document.body).findByRole("option", {name: "Approved"}))
        await canvas.findByRole("row", {name: /Bob Example/})

        await openTab(canvasElement, "Data")
        await openTab(canvasElement, "Approvals")
        // Coming back to the tab keeps the status chosen, not Needs review.
        await expect(await canvas.findByRole("row", {name: /Bob Example/})).toBeVisible()
        expect(canvas.getByRole("combobox", {name: "Status"})).toHaveTextContent("Approved")
        expect(lastApplicationsRead()?.filter).toMatchObject({
            "election_event_id": EVENT_ID,
            "status@_ilike": "accepted",
        })
        expect(canvas.queryByRole("row", {name: /Alice Example/})).toBeNull()
    },
}

export const ReadinessRequiresDataTab: Story = {
    args: {
        lockedDown: true,
        roles: [IPermissions.READINESS_CHECK, IPermissions.ELECTION_EVENT_READ],
    },
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        await expect(await within(canvasElement).findByText("Council")).toBeVisible()
        expect(
            within(canvasElement).queryByRole("button", {name: i18n.t("readiness.action")})
        ).toBeNull()
        expect(within(canvasElement).queryByRole("tab", {name: "Data"})).toBeNull()
        expect(within(canvasElement).queryByRole("tab", {name: "Logs"})).toBeNull()
    },
}

export const LockedDownData: Story = {
    args: {
        lockedDown: true,
        roles: [
            IPermissions.ELECTION_EVENT_DATA_TAB,
            IPermissions.READINESS_CHECK,
            IPermissions.ELECTION_EVENT_READ,
        ],
    },
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        expect(await tabNames(canvasElement)).toEqual(["Data"])
        const canvas = within(canvasElement)
        const button = await canvas.findByRole("button", {name: i18n.t("readiness.action")})
        expect(canvas.getAllByRole("button")).toEqual([button])
        expect(button.getBoundingClientRect().right).toBeLessThanOrEqual(
            canvas.getByRole("tablist").getBoundingClientRect().right
        )
        expect(canvas.queryByRole("textbox")).toBeNull()
        expect(canvasElement.querySelector("form")).toBeNull()
        expect(readsOf(data)).toEqual(["getOne sequent_backend_election_event"])
        await userEvent.click(button)
        const dialog = within(await within(document.body).findByRole("dialog"))
        expect(dialog.getByRole("button", {name: i18n.t("readiness.run")})).toBeDisabled()
        expect(graphql.calls).toEqual([expect.objectContaining({name: "GetReadinessEvents"})])
        await userEvent.click(dialog.getByRole("button", {name: i18n.t("readiness.close")}))
    },
}

export const LockedDownDataNeedsReadinessPermission: Story = {
    args: {lockedDown: true, roles: [IPermissions.ELECTION_EVENT_DATA_TAB]},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Council")).toBeVisible()
        expect(canvas.queryByRole("tab", {name: "Data"})).toBeNull()
        expect(await canvas.findByRole("alert")).toHaveTextContent(
            i18n.t("electionEventScreen.noAccessibleTabs")
        )
        expect(canvas.queryByRole("button", {name: i18n.t("readiness.action")})).toBeNull()
        expect(canvasElement.querySelector("form")).toBeNull()
        expect(graphql.calls).toEqual([])
    },
}

export const LockedDownDataLink: Story = {
    ...LockedDownData,
    parameters: {
        widgets: [],
        router: {
            path: "/sequent_backend_election_event/:id/*",
            initialEntries: [`/sequent_backend_election_event/${EVENT_ID}?tabId=data&tabIndex=-1`],
        },
    },
}

const runLockedDownReadiness =
    (passed: boolean): Story["play"] =>
    async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: i18n.t("readiness.action")}))
        const dialog = within(await within(document.body).findByRole("dialog"))
        expect(dialog.getByRole("button", {name: i18n.t("readiness.run")})).toBeDisabled()
        const testedEvent = dialog.getByRole("combobox", {name: i18n.t("readiness.testedEvent")})
        await waitFor(() => expect(testedEvent).toBeEnabled())
        await userEvent.click(testedEvent)
        await userEvent.click(
            await within(document.body).findByRole("option", {name: /Archived FTL/})
        )
        await userEvent.click(dialog.getByRole("button", {name: i18n.t("readiness.run")}))
        await expect(
            await dialog.findByText(i18n.t(passed ? "readiness.success" : "readiness.failed"))
        ).toBeVisible()
        for (const kind of [
            "configuration",
            "certified_voters",
            "official_zero",
            "tested_finished",
        ]) {
            expect(dialog.getByText(i18n.t(`logsScreen.readiness.checks.${kind}`))).toBeVisible()
        }
        expect(dialog.queryByText(i18n.t("logsScreen.readiness.checks.publication"))).toBeNull()
        expect(graphql.calls.filter(({name}) => name === "ReadinessPreflight")).toEqual([
            {
                name: "ReadinessPreflight",
                variables: {
                    official_event_id: EVENT_ID,
                    tested_event_id: "33333333-3333-4333-8333-333333333333",
                    preflight: true,
                },
                headers: {"x-hasura-role": IPermissions.READINESS_CHECK},
            },
        ])
        expect(graphql.calls.filter(({name}) => name === "ReadinessCheck")).toEqual([
            {
                name: "ReadinessCheck",
                variables: {
                    official_event_id: EVENT_ID,
                    tested_event_id: "33333333-3333-4333-8333-333333333333",
                },
                headers: {"x-hasura-role": IPermissions.READINESS_CHECK},
            },
        ])
        expect(dialog.queryByText("lockdown-readiness-entry") !== null).toBe(passed)
        expect(data.writes).toEqual([])
        await userEvent.click(dialog.getByRole("button", {name: i18n.t("readiness.close")}))
    }

export const LockedDownReadinessPass: Story = {
    ...LockedDownData,
    args: {...LockedDownData.args, readinessResult: "pass"},
    play: runLockedDownReadiness(true),
}
export const LockedDownReadinessFailure: Story = {
    ...LockedDownData,
    args: {...LockedDownData.args, readinessResult: "fail"},
    play: runLockedDownReadiness(false),
}

const expectForensicDashboardWidth = async (canvasElement: HTMLElement) => {
    const panel = await within(canvasElement).findByRole("region", {name: "IP Addresses"})
    await expect(panel).toBeVisible()
    const parent = panel.parentElement
    if (!parent) throw new Error("The forensic panel must have a dashboard parent")
    expect(panel.getBoundingClientRect().width).toBeCloseTo(parent.clientWidth, 0)
}

export const ForensicReviewWithCustomDashboard: Story = {
    args: {
        networkPolicy: ENetworkDataPolicy.FORENSIC_STORE,
        monitoring: EMonitoringListScenario.CONFIGURED,
        roles: [
            IPermissions.ADMIN_DASHBOARD_VIEW,
            IPermissions.MONITORING_VIEW,
            IPermissions.FORENSIC_READ,
        ],
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await waitFor(
            () => expect(graphql.calls.map(({name}) => name)).toContain("MonitoringGetDashboard"),
            {timeout: 10000}
        )
        await expectForensicDashboardWidth(canvasElement)
        expect(canvas.getAllByRole("region", {name: "IP Addresses"})).toHaveLength(1)
    },
}

export const ForensicReviewWhileDashboardLoads: Story = {
    ...ForensicReviewWithCustomDashboard,
    args: {...ForensicReviewWithCustomDashboard.args, monitoring: EMonitoringListScenario.LOADING},
    play: async ({canvasElement}) => {
        await waitFor(
            () => expect(graphql.calls.map(({name}) => name)).toContain("MonitoringListDashboards"),
            {timeout: 10000}
        )
        await expectForensicDashboardWidth(canvasElement)
    },
}

export const ForensicReviewOnStandardDashboard: Story = {
    ...ForensicReviewWhileDashboardLoads,
    args: {
        ...ForensicReviewWhileDashboardLoads.args,
        monitoring: EMonitoringListScenario.LEGACY,
        dashboard: "records",
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Eligible Voters")).toBeVisible()
        const dashboard = canvasElement.querySelector<HTMLElement>(".dashboard")
        if (!dashboard) throw new Error("The normal dashboard must be loaded")
        const panel = await canvas.findByRole("region", {name: "IP Addresses"})
        expect(panel.getBoundingClientRect().width).toBeCloseTo(
            dashboard.getBoundingClientRect().width,
            0
        )
        expect(panel.getBoundingClientRect().left).toBeCloseTo(
            dashboard.getBoundingClientRect().left,
            0
        )
    },
}

export const ForensicReviewOnStandardDashboardWide: Story = {
    ...ForensicReviewOnStandardDashboard,
    ...atViewport(1440),
}

export const ForensicReviewOnStandardDashboardTablet: Story = {
    ...ForensicReviewOnStandardDashboard,
    ...atViewport(820),
}
