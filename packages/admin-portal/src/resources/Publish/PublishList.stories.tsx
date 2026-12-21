// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import type {Identifier} from "react-admin"
import {EInitializeReportPolicy, EVotingStatus, browserTimeZone, i18n} from "@sequentech/ui-core"
import {formatZoned} from "@/lib/timezones/zonedFormat"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS, storyId} from "@/__stories__/fixtures"
import {atViewport} from "../../../../test-support/storybook/viewport"
import type {Sequent_Backend_Ballot_Publication} from "@/gql/graphql"
import {IPermissions} from "@/types/keycloak"
import {PublishList} from "./PublishList"
import {PublishStatus} from "./EPublishStatus"
import {EPublishType} from "./EPublishType"
import {canWritePublication} from "./publicationWrite"

interface Scenario {
    roles: string[]
    /** Whether the event has any publication. */
    publications: boolean
    /** Lists the publications of the council election only. */
    election: boolean
    gold: boolean
    reauthenticate: (url: string) => Promise<void>
    onGenerate: () => void
    setBallotPublicationId: (id: Identifier) => void
    onPreview: (id: Identifier) => void
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

const PUBLICATION_IDS = {
    first: storyId(8, 1),
    latest: storyId(8, 2),
    otherElection: storyId(8, 3),
}

const publication = (
    id: string,
    createdAt: string,
    overrides: Partial<Sequent_Backend_Ballot_Publication> = {}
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
        election: false,
        gold: true,
        reauthenticate: fn(async () => {}),
        onGenerate: fn(),
        setBallotPublicationId: fn(),
        onPreview: fn(),
    },
    argTypes: {
        reauthenticate: {table: {disable: true}},
        onGenerate: {table: {disable: true}},
        setBallotPublicationId: {table: {disable: true}},
        onPreview: {table: {disable: true}},
    },
    parameters: {
        expectedFailure: {
            reason: "The view and preview row actions are icon buttons with no accessible name.",
            a11y: ["button-name"],
        },
    },
    beforeEach: ({args}) => {
        sessionStorage.removeItem("pendingPublishAction")
        data = resourceBoundary({
            sequent_backend_ballot_publication: args.publications ? PUBLICATIONS : [],
        })
        graphql = graphqlBoundary({})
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
                onGenerate={args.onGenerate}
                onChangeStatus={() => {}}
                setBallotPublicationId={args.setBallotPublicationId}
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
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Publish History")).toBeVisible()
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        // Not yet published nor design published; created at, with its zone
        // label (the viewer's, outside the event).
        expect(cells(latest).slice(0, 5)).toEqual([
            PUBLICATION_IDS.latest,
            "",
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
        expect(args.setBallotPublicationId).toHaveBeenCalledWith(PUBLICATION_IDS.first)
        expect(args.onPreview).not.toHaveBeenCalled()
    },
}

export const PreviewAPublication: Story = {
    play: async ({canvasElement, args}) => {
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        await userEvent.click(rowAction(latest, "publish-preview-icon"))
        expect(args.onPreview).toHaveBeenCalledWith(PUBLICATION_IDS.latest)
        expect(args.setBallotPublicationId).not.toHaveBeenCalled()
    },
}

export const WithoutRowActions: Story = {
    args: {
        roles: [IPermissions.PUBLISH_READ, IPermissions.PUBLISH_WRITE],
    },
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const latest = await row(canvasElement, PUBLICATION_IDS.latest)
        expect(within(latest).queryByRole("button")).toBeNull()
        expect(within(canvasElement).queryByRole("button", {name: "Publish Changes"})).toBeNull()
    },
}

export const GenerateTheFirstPublication: Story = {
    args: {publications: false},
    parameters: {expectedFailure: null, widgets: ["EmptyWithStatus"]},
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
    parameters: {expectedFailure: null},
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
    parameters: {expectedFailure: null},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Generate Publication"}))
        expect(args.onGenerate).toHaveBeenCalledOnce()
    },
}

/** The same SBEI on the whole event's Publish tab: nothing to generate. */
export const SbeiCannotGenerateTheEvent: Story = {
    args: {publications: false, election: false, roles: SBEI_ROLES},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("No Publication Yet.")).toBeVisible()
        expect(canvas.queryByRole("button", {name: "Generate Publication"})).toBeNull()
    },
}

export const WithoutReadPermission: Story = {
    args: {roles: []},
    parameters: {expectedFailure: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText("No Publication Yet.")).toBeVisible()
        expect(canvas.queryByRole("button")).toBeNull()
        expect(data.calls).toEqual([])
    },
}

/**
 * The full toolbar at a narrow and a wide content width in a desktop window:
 * every button stays inside the panel, and only the narrow one wraps. Nothing
 * in the panel, the history table included, makes it wider, and the empty
 * filter form leaves no blank line above the buttons.
 */
const toolbarStaysInside =
    (buttonCount: number): Story["play"] =>
    async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const content = canvas.getByTestId("post-content")
        await row(canvasElement, PUBLICATION_IDS.latest)
        const publish = await canvas.findByRole("button", {name: "Publish Changes"})
        const toolbar = publish.closest(".list-actions")!
        const toolbarRow = publish.closest(".RaList-actions")!
        for (const width of [420, 1600]) {
            content.style.width = `${width}px`
            await waitFor(() => {
                const bounds = content.getBoundingClientRect()
                const buttons = within(toolbar as HTMLElement).getAllByRole("button")
                expect(buttons).toHaveLength(buttonCount)
                const rects = buttons.map((button) => button.getBoundingClientRect())
                for (const rect of rects) {
                    expect(rect.width).toBeGreaterThan(0)
                    expect(rect.left).toBeGreaterThanOrEqual(bounds.left - 1)
                    expect(rect.right).toBeLessThanOrEqual(bounds.right + 1)
                }
                const wrapped = rects[rects.length - 1].top >= rects[0].bottom
                expect(wrapped).toBe(width === 420)
                expect(content.scrollWidth).toBeLessThanOrEqual(content.clientWidth + 1)
                if (width === 1600) {
                    expect(toolbarRow.getBoundingClientRect().height).toBeLessThan(80)
                }
            })
        }
    }

const FULL_TOOLBAR_ROLES = [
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

/** The election's toolbar, with the initialization report. */
export const ResponsivePostActions: Story = {
    ...atViewport(1280),
    args: {election: true, roles: FULL_TOOLBAR_ROLES},
    decorators: narrowPanel,
    play: toolbarStaysInside(7),
}

/** The event's toolbar, which shares the layout but has no initialization report. */
export const ResponsiveEventActions: Story = {
    ...atViewport(1280),
    args: {election: false, roles: FULL_TOOLBAR_ROLES},
    decorators: narrowPanel,
    play: toolbarStaysInside(6),
}
