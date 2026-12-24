// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import type {Identifier} from "react-admin"
import {
    EInitializeReportPolicy,
    ETaskExecutionStatus,
    EVotingStatus,
    browserTimeZone,
    i18n,
} from "@sequentech/ui-core"
import {formatZoned} from "@/lib/timezones/zonedFormat"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS, eventRecord, storyId} from "@/__stories__/fixtures"
import {atViewport} from "../../../../test-support/storybook/viewport"
import type {
    Sequent_Backend_Ballot_Publication,
    Sequent_Backend_Election_Event,
} from "@/gql/graphql"
import {IPermissions} from "@/types/keycloak"
import {LockdownNowButton} from "../ElectionEvent/LockdownNowButton"
import {PublishList} from "./PublishList"
import {PublishStatus} from "./EPublishStatus"
import {EPublishType} from "./EPublishType"
import {canWritePublication} from "./publicationWrite"

interface Scenario {
    roles: string[]
    /** Whether the event has any publication. */
    publications: boolean
    /** Whether they include one in each state. */
    everyState: boolean
    /** Lists the publications of the council election only. */
    election: boolean
    gold: boolean
    /** Shows the event's lockdown button: to start one, or to end the current one. */
    lockdown?: "start" | "end"
    reauthenticate: (url: string) => Promise<void>
    onGenerate: () => void
    onView: (id: Identifier) => void
    onFollow: (id: Identifier) => void
    onReview: (id: Identifier) => void
    onPreview: (id: Identifier) => void
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

const PUBLICATION_IDS = {
    first: storyId(8, 1),
    latest: storyId(8, 2),
    otherElection: storyId(8, 3),
    replaced: storyId(8, 4),
    generating: storyId(8, 5),
    failed: storyId(8, 6),
    notGenerated: storyId(8, 7),
    designPublished: storyId(8, 8),
}
const TASK_IDS = {generating: storyId(10, 1), failed: storyId(10, 2)}

const publication = (
    id: string,
    createdAt: string,
    overrides: Partial<Sequent_Backend_Ballot_Publication> & {design_published_at?: string} = {}
) =>
    ({
        id,
        tenant_id: STORY_IDS.tenant,
        election_event_id: EVENT_ID,
        election_id: STORY_IDS.election,
        election_ids: [STORY_IDS.election],
        is_generated: true,
        published_at: null,
        created_at: createdAt,
        created_by_user_id: "admin",
        labels: {},
        annotations: {},
        ...overrides,
    }) as Sequent_Backend_Ballot_Publication

const PUBLICATIONS = [
    publication(PUBLICATION_IDS.first, "2026-01-10T09:00:00Z", {
        published_at: "2026-01-10T09:30:00Z",
    }),
    publication(PUBLICATION_IDS.latest, "2026-01-15T11:00:00Z"),
    publication(PUBLICATION_IDS.otherElection, "2026-01-12T10:00:00Z", {
        election_id: storyId(3, 9),
        election_ids: [storyId(3, 9)],
        published_at: "2026-01-12T10:30:00Z",
    }),
]

/** One publication in each state, besides those above. */
const EVERY_STATE = [
    ...PUBLICATIONS,
    publication(PUBLICATION_IDS.replaced, "2026-01-09T09:00:00Z", {
        deleted_at: "2026-01-10T09:30:00Z",
    }),
    publication(PUBLICATION_IDS.generating, "2026-01-20T09:00:00Z", {
        is_generated: false,
        annotations: {task_execution_id: TASK_IDS.generating},
    }),
    publication(PUBLICATION_IDS.failed, "2026-01-19T09:00:00Z", {
        is_generated: false,
        annotations: {task_execution_id: TASK_IDS.failed},
    }),
    publication(PUBLICATION_IDS.notGenerated, "2026-01-18T09:00:00Z", {is_generated: false}),
    publication(PUBLICATION_IDS.designPublished, "2026-01-17T09:00:00Z", {
        design_published_at: "2026-01-17T09:30:00Z",
    }),
]

const TASKS = [
    {
        id: TASK_IDS.generating,
        execution_status: ETaskExecutionStatus.IN_PROGRESS,
        logs: [],
        progress: {
            percentage: 47,
            message: {key: "ballotPublication.uploading", text: "Uploading ballot files"},
            unit: "files",
            done: 38400,
            total: 154000,
            updated_at: new Date().toISOString(),
        },
    },
    {
        id: TASK_IDS.failed,
        execution_status: ETaskExecutionStatus.FAILED,
        logs: [{created_date: "2026-01-19T09:01:00Z", log_text: "The ballot is too long"}],
        progress: null,
    },
]

const ALL_ROLES = [
    IPermissions.PUBLISH_READ,
    IPermissions.PUBLISH_WRITE,
    IPermissions.PUBLISH_CREATE,
    IPermissions.PUBLISH_CHANGES,
    IPermissions.EE_PUBLISH_VIEW,
    IPermissions.EE_PUBLISH_PREVIEW,
]

const channel = (enabled: boolean) => ({
    is_channel_enabled: enabled,
    status: EVotingStatus.NOT_STARTED,
})

const meta = {
    title: "Admin/Publish/PublishList",
    component: PublishList,
    args: {
        roles: ALL_ROLES,
        publications: true,
        everyState: false,
        election: false,
        gold: true,
        reauthenticate: fn(async () => {}),
        onGenerate: fn(),
        onView: fn(),
        onFollow: fn(),
        onReview: fn(),
        onPreview: fn(),
    },
    argTypes: {
        reauthenticate: {table: {disable: true}},
        onGenerate: {table: {disable: true}},
        onView: {table: {disable: true}},
        onFollow: {table: {disable: true}},
        onReview: {table: {disable: true}},
        onPreview: {table: {disable: true}},
    },
    beforeEach: ({args}) => {
        sessionStorage.removeItem("pendingPublishAction")
        data = resourceBoundary({
            sequent_backend_ballot_publication: !args.publications
                ? []
                : args.everyState
                  ? EVERY_STATE
                  : PUBLICATIONS,
        })
        graphql = graphqlBoundary({
            GetPublicationTasks: () => ({data: {sequent_backend_tasks_execution: TASKS}}),
        })
        return () => sessionStorage.removeItem("pendingPublishAction")
    },
    render: (args) => (
        <AdminStoryProvider
            boundary={graphql}
            dataProvider={data.provider}
            roles={args.roles}
            auth={{isGoldUser: () => args.gold, reauthWithGold: args.reauthenticate}}
        >
            <PublishList
                status={PublishStatus.Published}
                publishType={args.election ? EPublishType.Election : EPublishType.Event}
                electionStatus={null}
                electionPresentation={null}
                electionEventId={EVENT_ID}
                electionId={args.election ? STORY_IDS.election : undefined}
                onInitialize={() => {}}
                initializationReportPolicy={EInitializeReportPolicy.REQUIRED}
                canRead
                canWrite={canWritePublication(
                    (permission) => args.roles.includes(permission),
                    args.election ? EPublishType.Election : EPublishType.Event
                )}
                kioskModeEnabled={channel(false)}
                onlineModeEnabled={channel(true)}
                earlyVotingEnabled={channel(false)}
                telephoneVotingEnabled={channel(false)}
                changingStatus={false}
                eventActions={
                    args.lockdown ? (
                        <LockdownNowButton
                            event={eventRecord() as Sequent_Backend_Election_Event}
                            locked={args.lockdown === "end"}
                            iconOnly
                        />
                    ) : undefined
                }
                onGenerate={args.onGenerate}
                onChangeStatus={() => {}}
                onView={args.onView}
                onFollow={args.onFollow}
                onReview={args.onReview}
                onPreview={args.onPreview}
            />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const row = (canvasElement: HTMLElement, id: string) =>
    within(canvasElement).findByRole("row", {name: new RegExp(`^${id} `)})

const cells = (element: HTMLElement) =>
    within(element)
        .getAllByRole("cell")
        .map((cell) => cell.textContent)

const rowAction = (element: HTMLElement, icon: string) =>
    element.querySelector(`.${icon}`)?.closest("button") as HTMLButtonElement

export const Populated: Story = {
    parameters: {widgets: ["PublishHistory"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Publish History")).toBeVisible()
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        // Ready but not yet published nor design published; created at, with its zone
        // label (the viewer's, outside the event).
        expect(cells(latest).slice(0, 5)).toEqual([
            PUBLICATION_IDS.latest,
            "Not published",
            "",
            "",
            formatZoned("2026-01-15T11:00:00Z", browserTimeZone(), {
                t: i18n.t.bind(i18n),
                lang: i18n.language,
                seconds: true,
            }),
        ])
        // Newest first, across every election of the event.
        const ids = canvas
            .getAllByRole("row")
            .slice(1)
            .map((element) => cells(element)[0])
        expect(ids).toEqual([
            PUBLICATION_IDS.latest,
            PUBLICATION_IDS.otherElection,
            PUBLICATION_IDS.first,
        ])
        await expect(canvas.getByRole("button", {name: "Publish Changes"})).toBeVisible()
        expect(data.calls[0].args[1]).toMatchObject({
            filter: {election_event_id: EVENT_ID},
            sort: {field: "created_at", order: "DESC"},
        })
        expect(data.writes).toEqual([])
    },
}

export const ElectionPublications: Story = {
    args: {election: true},
    play: async ({canvasElement}) => {
        await row(canvasElement, PUBLICATION_IDS.latest)
        const ids = within(canvasElement)
            .getAllByRole("row")
            .slice(1)
            .map((element) => cells(element)[0])
        expect(ids).toEqual([PUBLICATION_IDS.latest, PUBLICATION_IDS.first])
        expect(data.calls[0].args[1]).toMatchObject({
            filter: {election_event_id: EVENT_ID, election_id: STORY_IDS.election},
        })
    },
}

export const ViewAPublication: Story = {
    play: async ({canvasElement, args}) => {
        const first = await row(canvasElement, PUBLICATION_IDS.first)
        await userEvent.click(rowAction(first, "publish-visibility-icon"))
        expect(args.onView).toHaveBeenCalledWith(PUBLICATION_IDS.first)
        expect(args.onPreview).not.toHaveBeenCalled()
    },
}

export const PreviewAPublication: Story = {
    play: async ({canvasElement, args}) => {
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        await userEvent.click(rowAction(latest, "publish-preview-icon"))
        expect(args.onPreview).toHaveBeenCalledWith(PUBLICATION_IDS.latest)
        expect(args.onView).not.toHaveBeenCalled()
    },
}

/** Each state in words, the live progress of the one being generated, and who can be published. */
export const EveryState: Story = {
    args: {everyState: true},
    parameters: {
        expectedFailure: {
            reason: "The orange label of the Design chip lacks contrast.",
            a11y: ["color-contrast"],
        },
    },
    play: async ({canvasElement, args}) => {
        const generating = await row(canvasElement, PUBLICATION_IDS.generating)
        await waitFor(() =>
            expect(within(generating).getByRole("progressbar")).toHaveAttribute(
                "aria-valuenow",
                "47"
            )
        )
        const states = {
            [PUBLICATION_IDS.first]: "Published",
            [PUBLICATION_IDS.latest]: "Not published",
            [PUBLICATION_IDS.replaced]: "Replaced",
            [PUBLICATION_IDS.failed]: "Failed",
            [PUBLICATION_IDS.notGenerated]: "Not generated",
            // The signed design is recorded, and its ballots can still be published.
            [PUBLICATION_IDS.designPublished]: "Not published",
        }
        for (const [id, state] of Object.entries(states)) {
            const element = await row(canvasElement, id)
            expect(cells(element)[1]).toBe(state)
            expect(Boolean(rowAction(element, "publish-publish-icon"))).toBe(
                state === "Not published"
            )
            // There is nothing to preview without ballots.
            expect(Boolean(rowAction(element, "publish-preview-icon"))).toBe(
                !["Failed", "Not generated"].includes(state)
            )
        }
        expect(rowAction(generating, "publish-publish-icon")).toBeUndefined()
        await userEvent.click(rowAction(generating, "publish-visibility-icon"))
        expect(args.onFollow).toHaveBeenCalledWith(PUBLICATION_IDS.generating)
        expect(args.onView).not.toHaveBeenCalled()
    },
}

/** The icon opens the review: nothing is published from the list. */
export const PublishASavedPublication: Story = {
    play: async ({canvasElement, args}) => {
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        await userEvent.click(rowAction(latest, "publish-publish-icon"))
        expect(args.onReview).toHaveBeenCalledWith(PUBLICATION_IDS.latest)
        expect(graphql.calls).toEqual([])
    },
}

export const WithoutRowActions: Story = {
    args: {
        roles: [IPermissions.PUBLISH_READ, IPermissions.PUBLISH_WRITE],
    },
    play: async ({canvasElement}) => {
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        expect(within(latest).queryByRole("button")).toBeNull()
        expect(within(canvasElement).queryByRole("button", {name: "Publish Changes"})).toBeNull()
    },
}

export const GenerateTheFirstPublication: Story = {
    args: {publications: false},
    parameters: {widgets: ["EmptyWithStatus"]},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("No Publication Yet.")).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Generate Publication"}))
        expect(args.onGenerate).toHaveBeenCalledOnce()
        expect(args.reauthenticate).not.toHaveBeenCalled()
    },
}

export const GenerationAsksForReauthentication: Story = {
    args: {publications: false, gold: false},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Generate Publication"}))
        await waitFor(() => expect(args.reauthenticate).toHaveBeenCalledOnce())
        // Back to the publish tab of the election event page.
        expect(args.reauthenticate).toHaveBeenCalledWith(expect.stringContaining("tabId=publish"))
        expect(sessionStorage.getItem("pendingPublishAction")).toBe(window.location.pathname)
        expect(args.onGenerate).not.toHaveBeenCalled()
    },
}

/** The COMELEC SBEI: its own Post's write, no generic Publish permissions. */
const SBEI_ROLES = [
    IPermissions.PUBLISH_READ,
    IPermissions.PUBLISH_ELECTION_WRITE,
    IPermissions.EE_PUBLISH_VIEW,
    IPermissions.EE_PUBLISH_PREVIEW,
]

/** sequentech/meta#15537: an SBEI generates its own Post's first publication. */
export const SbeiGeneratesItsOwnPost: Story = {
    args: {publications: false, election: true, roles: SBEI_ROLES},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Generate Publication"}))
        expect(args.onGenerate).toHaveBeenCalledOnce()
    },
}

/** The same SBEI on the whole event's Publish tab: nothing to generate. */
export const SbeiCannotGenerateTheEvent: Story = {
    args: {publications: false, election: false, roles: SBEI_ROLES},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("No Publication Yet.")).toBeVisible()
        expect(canvas.queryByRole("button", {name: "Generate Publication"})).toBeNull()
    },
}

export const WithoutReadPermission: Story = {
    args: {roles: []},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("No Publication Yet.")).toBeVisible()
        expect(canvas.queryByRole("button")).toBeNull()
        expect(data.calls).toEqual([])
    },
}

/**
 * The full toolbar in a very narrow panel, in the page beside its sidebar and
 * in a wide one: always one row of joined icons at the right, inside the panel.
 * The history table doesn't make the panel wider, and the empty filter form
 * leaves no blank line above the buttons.
 */
const toolbarStaysOnOneRow =
    (names: string[]): Story["play"] =>
    async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const content = canvas.getByTestId("post-content")
        await row(canvasElement, PUBLICATION_IDS.latest)
        const publish = await canvas.findByRole("button", {name: "Publish Changes"})
        const toolbar = publish.closest<HTMLElement>(".list-actions")!
        const toolbarRow = publish.closest(".RaList-actions")!
        const buttons = names.map((name) => within(toolbar).getByRole("button", {name}))
        expect(within(toolbar).getAllByRole("button")).toEqual(buttons)
        const icons = buttons.map((button) => button.querySelector("svg")!.innerHTML)
        expect(new Set(icons).size).toBe(names.length)
        for (const width of [420, 960, 1600]) {
            content.style.width = `${width}px`
            await waitFor(() => {
                const bounds = content.getBoundingClientRect()
                const rects = buttons.map((button) => button.getBoundingClientRect())
                rects.forEach((rect, index) => {
                    expect(rect.width).toBeLessThan(50)
                    expect(rect.top).toBe(rects[0].top)
                    if (index) expect(rect.left).toBeCloseTo(rects[index - 1].right, 0)
                })
                expect(rects[0].left).toBeGreaterThanOrEqual(bounds.left)
                expect(
                    Math.abs(toolbar.getBoundingClientRect().right - rects.at(-1)!.right)
                ).toBeLessThan(1)
                expect(bounds.right - rects.at(-1)!.right).toBeLessThan(30)
                expect(content.scrollWidth).toBeLessThanOrEqual(content.clientWidth + 1)
                expect(toolbarRow.getBoundingClientRect().height).toBeLessThan(80)
            })
        }
        content.style.width = "960px"
    }

const FULL_TOOLBAR_ROLES = [
    IPermissions.SCHEDULED_EVENT_WRITE,
    ...ALL_ROLES,
    IPermissions.EE_PUBLISH_COLUMNS,
    IPermissions.EE_PUBLISH_FILTERS,
    IPermissions.ADMIN_CEREMONY,
    IPermissions.ELECTION_STATE_WRITE,
    IPermissions.PUBLISH_START_VOTING,
    IPermissions.PUBLISH_PAUSE_VOTING,
    IPermissions.PUBLISH_STOP_VOTING,
]

const narrowPanel: NonNullable<Story["decorators"]> = [
    (Story) => (
        <div data-testid="post-content" style={{width: 420}}>
            <Story />
        </div>
    ),
]

const VOTING_BUTTONS = ["Start Voting", "Pause Voting", "Stop Voting"]

/** The election's toolbar, with the initialization report. */
export const PostToolbarOnOneRow: Story = {
    ...atViewport(1280),
    args: {election: true, roles: FULL_TOOLBAR_ROLES},
    decorators: narrowPanel,
    play: toolbarStaysOnOneRow([
        "Columns",
        "Add filter",
        "Generate Initialization Report",
        ...VOTING_BUTTONS,
        "Publish Changes",
    ]),
}

/** The event's toolbar, with Lock down now and no initialization report. */
export const EventToolbarOnOneRow: Story = {
    ...atViewport(1280),
    args: {lockdown: "start", roles: FULL_TOOLBAR_ROLES},
    decorators: narrowPanel,
    play: toolbarStaysOnOneRow([
        "Columns",
        "Add filter",
        "Lock down now",
        ...VOTING_BUTTONS,
        "Publish Changes",
    ]),
}

/** The event's toolbar on a wider screen, with the button that ends the lockdown. */
export const EventToolbarEndsLockdown: Story = {
    ...atViewport(1440),
    args: {lockdown: "end", roles: FULL_TOOLBAR_ROLES},
    decorators: narrowPanel,
    play: toolbarStaysOnOneRow([
        "Columns",
        "Add filter",
        "End lockdown now",
        ...VOTING_BUTTONS,
        "Publish Changes",
    ]),
}

/** Every icon says what it does on hover, a disabled one too, and on keyboard focus. */
export const ToolbarTooltips: Story = {
    ...atViewport(1280),
    args: {lockdown: "start", roles: FULL_TOOLBAR_ROLES},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const body = within(document.body)
        await row(canvasElement, PUBLICATION_IDS.latest)
        const tooltips = {
            "Columns": "Choose the columns to show",
            "Add filter": "Add filter",
            "Lock down now": "Lock down now",
            "Start Voting": "Start Voting",
            "Pause Voting": "Pause Voting",
            "Stop Voting": "Stop Voting",
            "Publish Changes": "Publish Changes",
        }
        for (const [name, tooltip] of Object.entries(tooltips)) {
            const button = canvas.getByRole("button", {name})
            // The pointer reaches the wrapper of a disabled button, not the button.
            const item = button.closest<HTMLElement>(".toolbar-item")!
            await userEvent.hover(item)
            await waitFor(() => expect(body.getByRole("tooltip")).toHaveTextContent(tooltip))
            await userEvent.unhover(item)
            await waitFor(() => expect(body.queryByRole("tooltip")).toBeNull())
        }
        // No channel is open: there is nothing to pause or stop.
        expect(canvas.getByRole("button", {name: "Stop Voting"})).toBeDisabled()

        canvas.getByRole("button", {name: "Add filter"}).focus()
        await userEvent.tab()
        expect(canvas.getByRole("button", {name: "Lock down now"})).toHaveFocus()
        await waitFor(() => expect(body.getByRole("tooltip")).toHaveTextContent("Lock down now"))
    },
}
