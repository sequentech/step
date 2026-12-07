// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {STORY_IDS, eventRecord} from "@/__stories__/fixtures"
import React, {useContext} from "react"
import type {StoryObj} from "@storybook/react"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {RecordContextProvider, type RaRecord} from "react-admin"
import {
    AdminStoryProvider,
    EVENT_ID,
    TENANT_ID,
    graphqlBoundary,
} from "@/__stories__/AdminStoryProvider"
import {dataBoundary} from "@/__stories__/dataBoundary"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {SigningProvider} from "@/components/signing/SigningProvider"
import {fakeApi, makePanel} from "@/components/signing/__stories__/fixtures"
import type {ISigningApi} from "@/lib/signing/api"
import {SigningAction} from "@/lib/signing/types"
import englishTranslation from "@/translations/en"
import {Publish} from "./Publish"
import {EPublishType} from "./EPublishType"

const ELECTION_ID = "33333333-3333-4333-8333-333333333333"
const PUBLICATION_ID = "88888888-8888-4888-8888-888888888888"
const TASK_ID = "99999999-9999-4999-8999-999999999999"
const FIXED_TIME = "2026-01-15T12:00:00Z"
const REQUEST_ID = "55555555-5555-4555-8555-555555555555"
const permissions = [
    "publish-read",
    "publish-write",
    "publish-create",
    "publish-changes",
    "election-event-publish-back-button",
]
/** What starting, stopping and initializing voting at a Post also need. */
const votingPermissions = [
    "election-state-write",
    "publish-start-voting",
    "publish-stop-voting",
    "admin-ceremony",
]
interface Scenario {
    election: boolean
    large: boolean
    generationFails: boolean
    taskFails: boolean
    publicationFails: boolean
    /** The protected action this story's routes answer a signing request for, if any. */
    signing: SigningAction | null
    /** The Post's online voting status. */
    votingStatus: "NOT_STARTED" | "OPEN"
    /** The story starts or stops voting and initializes the Post. */
    voting: boolean
}
let boundary: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof dataBoundary>
let completeTask: () => void
let generationFails = false
let publicationFails = false
let signingApi: ReturnType<typeof fakeApi>
const record = (votingStatus: Scenario["votingStatus"]) => ({
    id: EVENT_ID,
    tenant_id: TENANT_ID,
    status: {voting_status: votingStatus},
    voting_channels: {online: true},
    presentation: {},
})
const electionRecord = (votingStatus: Scenario["votingStatus"]) => ({
    ...record(votingStatus),
    id: ELECTION_ID,
    election_event_id: EVENT_ID,
    keys_ceremony_id: STORY_IDS.keysCeremony,
    // The Post's policy asks for its initialization report, which Publish starts.
    presentation: {initialization_report_policy: "required"},
})

/** The configuration version a publication's request publishes. */
const CONFIGURATION_VERSION = "18"

/** What each protected action's request signs in these stories. */
const SUBJECTS: Partial<Record<SigningAction, Record<string, unknown>>> = {
    [SigningAction.ApproveConfiguration]: {
        ballot_publication_id: PUBLICATION_ID,
        ballots_and_contests: "changed",
        digest: "5e2c19d0a4b1c7e3f9d2a8b6c4e0f1a3b5d7c9e1f3a5b7d9c1e3f5a7b9d77a4a",
        scheduled_events: 2,
        signing_rules: ["transmit-results=1>2"],
    },
    [SigningAction.CloseVoting]: {channels: ["ONLINE"], from: ["ONLINE=OPEN"]},
    [SigningAction.InitializeVoting]: {publication_id: PUBLICATION_ID},
}

/** A route's answer while the action waits for signatures. */
const waiting = (action: SigningAction | null, current: SigningAction) =>
    action === current
        ? {
              signing_request: {
                  id: REQUEST_ID,
                  code: "7F3A-91C2",
                  required: 2,
                  expires_at: "2099-05-12T11:30:00Z",
              },
          }
        : {}

function Fixture({election, voting, votingStatus}: Scenario) {
    const auth = useContext(AuthContext)
    const settings = useContext(SettingsContext)
    const granted = voting ? [...permissions, ...votingPermissions] : permissions
    return (
        <AdminStoryProvider boundary={boundary} dataProvider={data.provider}>
            <AuthContext.Provider
                value={{
                    ...auth,
                    tenantId: TENANT_ID,
                    isAuthenticated: true,
                    isGoldUser: () => true,
                    isAuthorized: (_super, tenant, permission) =>
                        tenant === TENANT_ID &&
                        (Array.isArray(permission) ? permission : [permission]).every((p) =>
                            granted.includes(p)
                        ),
                }}
            >
                <SettingsContext.Provider
                    value={{
                        ...settings,
                        globalSettings: {
                            ...settings.globalSettings,
                            QUERY_FAST_POLL_INTERVAL_MS: 50,
                        },
                    }}
                >
                    <RecordContextProvider
                        value={election ? electionRecord(votingStatus) : record(votingStatus)}
                    >
                        <SigningProvider api={signingApi as ISigningApi}>
                            <main>
                                <Publish
                                    electionEventId={EVENT_ID}
                                    electionId={election ? ELECTION_ID : undefined}
                                    type={election ? EPublishType.Election : EPublishType.Event}
                                />
                            </main>
                        </SigningProvider>
                    </RecordContextProvider>
                </SettingsContext.Provider>
            </AuthContext.Provider>
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Publish/Publish",
    component: Publish,
    args: {
        election: false,
        large: false,
        generationFails: false,
        taskFails: false,
        publicationFails: false,
        signing: null,
        votingStatus: "NOT_STARTED",
        voting: false,
    },
    beforeEach: async ({args}) => {
        const panel = await makePanel({
            action: args.signing ?? SigningAction.ApproveConfiguration,
            subject: SUBJECTS[args.signing ?? SigningAction.ApproveConfiguration],
            required: 2,
        })
        signingApi = fakeApi(
            panel.request.action === SigningAction.ApproveConfiguration
                ? {...panel, request: {...panel.request, config_revision: CONFIGURATION_VERSION}}
                : panel
        )
        sessionStorage.removeItem("pendingPublishAction")
        generationFails = args.generationFails
        publicationFails = args.publicationFails
        let taskReady = false
        // Starting, stopping and initializing voting come after a publication.
        let generated = args.voting
        let published = args.voting
        completeTask = () => {
            taskReady = true
        }
        const publication = () => ({
            id: PUBLICATION_ID,
            tenant_id: TENANT_ID,
            election_event_id: EVENT_ID,
            election_id: args.election ? ELECTION_ID : null,
            is_generated: generated,
            published_at: published ? FIXED_TIME : null,
            created_at: "2026-01-15T11:00:00Z",
        })
        boundary = graphqlBoundary(
            {
                GetScheduledOutcomes: () => ({
                    data: {get_scheduled_outcomes: {outcomes: [], retained_closes: []}},
                }),
                GetLifecycleSnapshots: () => ({data: {get_lifecycle_snapshots: {snapshots: []}}}),
                // A configuration approval's panel compares with the previous approval: none yet.
                GetConfigurationApprovals: () => ({data: {current: null, approvals: []}}),
                GenerateBallotPublication: () => {
                    if (generationFails)
                        throw new Error("Synthetic publication generation unavailable")
                    return {
                        data: {
                            generate_ballot_publication: {
                                ballot_publication_id: PUBLICATION_ID,
                                task_execution: {
                                    id: TASK_ID,
                                    execution_status: "STARTED",
                                    logs: [],
                                },
                            },
                        },
                    }
                },
                GetTaskById: () => {
                    if (taskReady && !args.taskFails) generated = true
                    return {
                        data: {
                            sequent_backend_tasks_execution: [
                                {
                                    id: TASK_ID,
                                    tenant_id: TENANT_ID,
                                    election_event_id: EVENT_ID,
                                    execution_status: taskReady
                                        ? args.taskFails
                                            ? "FAILED"
                                            : "SUCCESS"
                                        : "STARTED",
                                    type: "GENERATE_BALLOT_PUBLICATION",
                                    start_at: FIXED_TIME,
                                    end_at: taskReady ? FIXED_TIME : null,
                                    logs: args.taskFails
                                        ? [{log_text: "Synthetic ballot exceeded maximum size"}]
                                        : [],
                                    annotations: {},
                                    executed_by_user: "admin",
                                },
                            ],
                        },
                    }
                },
                GetBallotPublicationChange: ({variables}) => ({
                    data: {
                        get_ballot_publication_changes: {
                            previous: {
                                ballot_publication_id: "previous-publication",
                                ballot_styles: [
                                    {id: "previous-style", ballot_eml: "Previous council"},
                                ],
                            },
                            current: {
                                ballot_publication_id: PUBLICATION_ID,
                                ballot_styles: args.large
                                    ? Array.from(
                                          {
                                              length:
                                                  typeof variables.limit === "number"
                                                      ? variables.limit
                                                      : 60,
                                          },
                                          (_, index) => ({
                                              id: `style-${String(index).padStart(3, "0")}`,
                                              tenant_id: TENANT_ID,
                                              election_event_id: EVENT_ID,
                                              election_id: ELECTION_ID,
                                              ballot_eml: `Publication marker ${String(index).padStart(3, "0")}`,
                                              ballot_signature: null,
                                              annotations: {},
                                              labels: {},
                                              created_at: FIXED_TIME,
                                              last_updated_at: FIXED_TIME,
                                          })
                                      )
                                    : [{id: "revised-style", ballot_eml: "Revised council"}],
                            },
                        },
                    },
                }),
                PublishBallot: () => {
                    if (publicationFails) throw new Error("Synthetic publication write failed")
                    const answer = waiting(args.signing, SigningAction.ApproveConfiguration)
                    published = !answer.signing_request
                    return {
                        data: {publish_ballot: {ballot_publication_id: PUBLICATION_ID, ...answer}},
                    }
                },
                // VOTE-FREEZE: with Seal at close, an event-wide Start leaves a
                // closed Post closed and says so.
                UpdateEventVotingStatus: () => ({
                    data: {
                        update_event_voting_status: {
                            election_event_id: EVENT_ID,
                            skipped_elections: [
                                {
                                    election_id: ELECTION_ID,
                                    election_name: "Madrid Post",
                                    reason: "ballot-box-seal-policy",
                                },
                            ],
                        },
                    },
                }),
                UpdateElectionVotingStatus: () => ({
                    data: {
                        update_election_voting_status: {
                            election_id: ELECTION_ID,
                            ...waiting(args.signing, SigningAction.CloseVoting),
                        },
                    },
                }),
                CreateTallyCeremony: () => {
                    const answer = waiting(args.signing, SigningAction.InitializeVoting)
                    return {
                        data: {
                            create_tally_ceremony: {
                                tally_session_id: answer.signing_request ? null : TASK_ID,
                                ...answer,
                            },
                        },
                    }
                },
            },
            {schema: true}
        )
        data = dataBoundary({
            getList: async <RecordType extends RaRecord>(resource: string) => {
                // The election's fired scheduled transitions and the event's zones: none here.
                if (
                    resource === "sequent_backend_area" ||
                    resource === "sequent_backend_scheduled_event" ||
                    resource === "sequent_backend_election"
                ) {
                    return {data: [] as RecordType[], total: 0}
                }
                if (resource !== "sequent_backend_ballot_publication") {
                    data.unexpected.push(resource)
                    throw new Error(`Unexpected list ${resource}`)
                }
                return {
                    data: (published ? [publication()] : []) as unknown as RecordType[],
                    total: published ? 1 : 0,
                }
            },
            getOne: async <RecordType extends RaRecord>(
                resource: string,
                {id}: {id: string | number}
            ) => {
                if (resource === "sequent_backend_election_event" && id === EVENT_ID) {
                    return {data: eventRecord() as unknown as RecordType}
                }
                if (resource === "sequent_backend_election" && id === ELECTION_ID) {
                    return {data: electionRecord(args.votingStatus) as unknown as RecordType}
                }
                if (resource !== "sequent_backend_ballot_publication" || id !== PUBLICATION_ID) {
                    data.unexpected.push(`${resource}/${id}`)
                    throw new Error("Unexpected publication record")
                }
                return {data: publication() as unknown as RecordType}
            },
        })
        await boundary.ready
        return () => {
            expect(boundary.unexpected).toEqual([])
            expect(data.unexpected).toEqual([])
            boundary.client.stop()
            sessionStorage.removeItem("pendingPublishAction")
        }
    },
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

async function generate(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await userEvent.click(await canvas.findByRole("button", {name: "Generate Publication"}))
    await waitFor(() => expect(boundary.calls.some(({name}) => name === "GetTaskById")).toBe(true))
    expect(boundary.calls.filter(({name}) => name === "GetBallotPublicationChange")).toEqual([])
    expect(boundary.calls.filter(({name}) => name === "PublishBallot")).toEqual([])
    completeTask()
    await waitFor(() =>
        expect(boundary.calls.some(({name}) => name === "GetBallotPublicationChange")).toBe(true)
    )
    await waitFor(() => expect(canvas.queryByRole("progressbar")).not.toBeInTheDocument())
    return canvas
}

export const EventGenerationAndPublication: Story = {
    play: async ({canvasElement}) => {
        const canvas = await generate(canvasElement)
        await expect(await canvas.findByText(/Revised council/)).toBeVisible()
        const generation = boundary.calls.find(({name}) => name === "GenerateBallotPublication")!
        expect(generation.variables).toEqual({electionEventId: EVENT_ID})
        const changes = boundary.calls.find(({name}) => name === "GetBallotPublicationChange")!
        expect(changes.variables).toEqual({
            electionEventId: EVENT_ID,
            ballotPublicationId: PUBLICATION_ID,
            limit: 50,
        })
        await userEvent.click(canvas.getAllByRole("button", {name: "Publish Changes"}).at(-1)!)
        await waitFor(() =>
            expect(boundary.calls.filter(({name}) => name === "PublishBallot")).toHaveLength(1)
        )
        expect(boundary.calls.find(({name}) => name === "PublishBallot")!.variables).toEqual({
            electionEventId: EVENT_ID,
            ballotPublicationId: PUBLICATION_ID,
        })
        await expect(await canvas.findByText(PUBLICATION_ID)).toBeVisible()
        await expect(
            await canvas.findByText("Jan 15, 2026, 12:00:00 PM UTC", {exact: false})
        ).toBeVisible()
    },
}

/** The details keep a failure's reason until the user goes back to the list. */
async function failureShown(canvasElement: HTMLElement, reason: string) {
    const canvas = within(canvasElement)
    // The error notification is an alert too.
    const title = await canvas.findByText("Error publishing ballot publication")
    const alert = title.closest("[role=alert]") as HTMLElement
    await expect(alert).toHaveTextContent(reason)
    await expect(canvas.getByRole("button", {name: "Publish Changes"})).toBeDisabled()
    await userEvent.click(canvas.getByRole("button", {name: "Back"}))
    await expect(await canvas.findByRole("button", {name: "Generate Publication"})).toBeEnabled()
    expect(canvas.queryByText("Error publishing ballot publication")).toBeNull()
}

export const GenerationRequestFailureKeepsItsReason: Story = {
    args: {generationFails: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Generate Publication"}))
        await waitFor(() =>
            expect(
                within(document.body).getByText("Error loading ballot publication")
            ).toBeVisible()
        )
        await failureShown(canvasElement, "Synthetic publication generation unavailable")
        expect(
            boundary.calls.filter(({name}) => name === "GetTaskById" || name === "PublishBallot")
        ).toEqual([])
    },
}

export const ElectionGenerationKeepsBothScopeIds: Story = {
    args: {election: true},
    play: async ({canvasElement}) => {
        const canvas = await generate(canvasElement)
        await expect(await canvas.findByText(/Revised council/)).toBeVisible()
        expect(
            boundary.calls.find(({name}) => name === "GenerateBallotPublication")!.variables
        ).toEqual({electionEventId: EVENT_ID, electionId: ELECTION_ID})
        expect(
            data.calls.filter(
                ({method, args}) =>
                    method === "getList" && args[0] === "sequent_backend_ballot_publication"
            )[0].args[1]
        ).toMatchObject({
            filter: {election_event_id: EVENT_ID, election_id: ELECTION_ID},
        })
        expect(boundary.calls.filter(({name}) => name === "PublishBallot")).toEqual([])
    },
}

export const FailedGenerationTaskShowsItsReasonWithoutPublishing: Story = {
    args: {taskFails: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Generate Publication"}))
        await waitFor(() =>
            expect(boundary.calls.some(({name}) => name === "GetTaskById")).toBe(true)
        )
        completeTask()
        await waitFor(() =>
            expect(
                within(document.body).getByText(
                    "Ballot style generation failed: Synthetic ballot exceeded maximum size"
                )
            ).toBeVisible()
        )
        await failureShown(canvasElement, "Synthetic ballot exceeded maximum size")
        expect(
            boundary.calls.filter(({name}) =>
                ["GetBallotPublicationChange", "PublishBallot"].includes(name)
            )
        ).toEqual([])
    },
}

export const PublishFailureKeepsDiffAndRetriesSamePublication: Story = {
    args: {publicationFails: true},
    play: async ({canvasElement}) => {
        const canvas = await generate(canvasElement)
        await expect(await canvas.findByText(/Revised council/)).toBeVisible()
        await userEvent.click(canvas.getAllByRole("button", {name: "Publish Changes"}).at(-1)!)
        const alert = await canvas.findByRole("alert")
        await expect(alert).toHaveTextContent("Error publishing ballot publication")
        await expect(alert).toHaveTextContent("Synthetic publication write failed")
        await expect(canvas.getByText(/Revised council/)).toBeVisible()
        expect(boundary.calls.filter(({name}) => name === "PublishBallot")).toHaveLength(1)
        publicationFails = false
        await userEvent.click(canvas.getAllByRole("button", {name: "Publish Changes"}).at(-1)!)
        await expect(await canvas.findByText(PUBLICATION_ID)).toBeVisible()
        const publications = boundary.calls.filter(({name}) => name === "PublishBallot")
        expect(publications).toHaveLength(2)
        expect(publications.map(({variables}) => variables)).toEqual([
            {electionEventId: EVENT_ID, ballotPublicationId: PUBLICATION_ID},
            {electionEventId: EVENT_ID, ballotPublicationId: PUBLICATION_ID},
        ])
    },
}

export const LargeDiffRequiresConfirmationBeforeFetchingAllStyles: Story = {
    args: {large: true},
    play: async ({canvasElement}) => {
        const canvas = await generate(canvasElement)
        await expect(await canvas.findByText(/Publication marker 000/)).toBeVisible()
        expect(canvas.queryByText(/Publication marker 049/)).not.toBeInTheDocument()
        expect(canvas.queryByText(/Publication marker 059/)).not.toBeInTheDocument()
        const initialRequests = boundary.calls.filter(
            ({name}) => name === "GetBallotPublicationChange"
        )
        expect(initialRequests).toHaveLength(1)
        expect(initialRequests[0].variables.limit).toBe(50)
        const showMore = () => canvas.getAllByRole("button", {name: "Show More"})[0]
        await expect(showMore()).toHaveAttribute("aria-expanded", "false")
        const current = canvas.getByRole("region", {name: "Current"})
        const changes = canvas.getByRole("region", {name: "Changes to Publish"})
        const controlled = document.getElementById(showMore().getAttribute("aria-controls")!)
        expect(controlled).toContainElement(current)
        expect(controlled).toContainElement(changes)
        current.focus()
        await expect(current).toHaveFocus()
        await userEvent.tab()
        await expect(showMore()).toHaveFocus()
        await userEvent.tab()
        await expect(changes).toHaveFocus()
        await userEvent.click(showMore())
        let dialog = within(await within(document.body).findByRole("dialog"))
        await waitFor(() =>
            expect(
                dialog.getByText(/Rendering all changes might make the page unresponsive/)
            ).toBeVisible()
        )
        await userEvent.click(dialog.getByRole("button", {name: "Cancel"}))
        await waitFor(() =>
            expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        )
        expect(
            boundary.calls.filter(({name}) => name === "GetBallotPublicationChange")
        ).toHaveLength(1)
        await userEvent.click(showMore())
        dialog = within(await within(document.body).findByRole("dialog"))
        await userEvent.click(dialog.getByRole("button", {name: "Confirm"}))
        await waitFor(() =>
            expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        )
        await expect(await canvas.findByText(/Publication marker 059/)).toBeVisible()
        const requests = boundary.calls.filter(({name}) => name === "GetBallotPublicationChange")
        expect(requests).toHaveLength(2)
        expect(requests[1].variables).toEqual({
            electionEventId: EVENT_ID,
            ballotPublicationId: PUBLICATION_ID,
        })
        await expect(canvas.getAllByRole("button", {name: "Show Less"})[0]).toHaveAttribute(
            "aria-expanded",
            "true"
        )
        await userEvent.click(canvas.getAllByRole("button", {name: "Show Less"})[0])
        await waitFor(() =>
            expect(canvas.queryByText(/Publication marker 059/)).not.toBeInTheDocument()
        )
        expect(boundary.calls.filter(({name}) => name === "PublishBallot")).toEqual([])
    },
}

/** The signing panel the provider opened, once it loaded the request. */
async function signingPanel() {
    await waitFor(() => expect(signingApi.getRequest).toHaveBeenCalled())
    const drawer = await waitFor(() => {
        const paper = document.querySelector(".MuiDrawer-paper") as HTMLElement | null
        expect(paper).not.toBeNull()
        return paper as HTMLElement
    })
    await waitFor(() => expect(drawer).toBeVisible())
    return within(drawer)
}

async function confirm() {
    const dialog = within(await within(document.body).findByRole("dialog"))
    await userEvent.click(dialog.getByRole("button", {name: "Confirm"}))
}

/** Publishing a configuration version opens its request with the changes it signs. */
export const PublishingWaitsForSignatures: Story = {
    args: {signing: SigningAction.ApproveConfiguration},
    play: async ({canvasElement}) => {
        const canvas = await generate(canvasElement)
        await userEvent.click(canvas.getAllByRole("button", {name: "Publish Changes"}).at(-1)!)
        const panel = await signingPanel()
        const subject = SUBJECTS[SigningAction.ApproveConfiguration]!
        const row = (label: string) =>
            panel.getByRole("rowheader", {name: label}).nextElementSibling?.textContent
        // The version it publishes, and what changes in it (draft Other staff 2).
        await expect(
            panel.getByText(`Configuration version ${CONFIGURATION_VERSION}`, {exact: false})
        ).toBeVisible()
        await expect(panel.getByRole("heading", {name: "Changes in this version"})).toBeVisible()
        // Codes in the organization's words: each rule after and before.
        const words = englishTranslation.translations.signing
        expect(row("Signing rules")).toBe(
            `${words.actions["transmit-results"].label}: needs 2 (was 1)`
        )
        expect(row("Ballots and contests")).toBe(words.values.ballots_and_contests.changed)
        expect(row("New scheduled events")).toBe(String(subject.scheduled_events))
        expect(row("Configuration SHA-256")).toBe(subject.digest)
        expect(signingApi.getRequest).toHaveBeenCalledWith(REQUEST_ID)
        // Nothing is published while it waits.
        expect(within(document.body).queryByText("Ballot published")).toBeNull()
        expect(boundary.calls.filter(({name}) => name === "PublishBallot")).toHaveLength(1)
    },
}

async function stopOnlineVoting(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await userEvent.click(await canvas.findByRole("button", {name: "Stop Voting"}))
    await userEvent.click(
        await within(document.body).findByRole("menuitem", {name: "Stop Online Voting"})
    )
    await confirm()
    await waitFor(() =>
        expect(
            boundary.calls.filter(({name}) => name === "UpdateElectionVotingStatus")
        ).toHaveLength(1)
    )
    expect(
        boundary.calls.find(({name}) => name === "UpdateElectionVotingStatus")!.variables
    ).toEqual({
        votingStatus: "CLOSED",
        electionId: ELECTION_ID,
        electionEventId: EVENT_ID,
        votingChannel: ["ONLINE"],
    })
    return canvas
}

/** Closing a Post opens its request instead of closing it. */
export const ClosingAPostWaitsForSignatures: Story = {
    args: {election: true, voting: true, votingStatus: "OPEN", signing: SigningAction.CloseVoting},
    play: async ({canvasElement}) => {
        const canvas = await stopOnlineVoting(canvasElement)
        const panel = await signingPanel()
        expect(
            panel.getByRole("rowheader", {name: "Channels"}).nextElementSibling?.textContent
        ).toBe(englishTranslation.translations.signing.values.channels.ONLINE)
        expect(within(document.body).queryByText("Election status changed")).toBeNull()
        // The stop button is not left loading: nothing changed yet.
        await waitFor(() =>
            expect(canvas.getByRole("button", {name: "Stop Voting", hidden: true})).toBeEnabled()
        )
    },
}

/** With the rule off, closing a Post closes it as before. */
export const ClosingAPostWithoutSignatures: Story = {
    args: {election: true, voting: true, votingStatus: "OPEN"},
    play: async ({canvasElement}) => {
        await stopOnlineVoting(canvasElement)
        const message = await within(document.body).findByText("Election status changed")
        await waitFor(() => expect(message).toBeVisible())
        expect(signingApi.getRequest).not.toHaveBeenCalled()
        expect(document.querySelector(".MuiDrawer-paper")).toBeNull()
    },
}

async function initialize(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await userEvent.click(
        await canvas.findByRole("button", {name: "Generate Initialization Report"})
    )
    await confirm()
    await waitFor(() =>
        expect(boundary.calls.filter(({name}) => name === "CreateTallyCeremony")).toHaveLength(1)
    )
    expect(boundary.calls.find(({name}) => name === "CreateTallyCeremony")!.variables).toEqual({
        election_event_id: EVENT_ID,
        election_ids: [ELECTION_ID],
        tally_type: "INITIALIZATION_REPORT",
    })
}

/** Initializing a Post (its initialization report) opens its request. */
export const InitializingAPostWaitsForSignatures: Story = {
    args: {election: true, voting: true, signing: SigningAction.InitializeVoting},
    play: async ({canvasElement}) => {
        await initialize(canvasElement)
        const panel = await signingPanel()
        expect(
            panel.getByRole("rowheader", {name: "Ballot publication"}).nextElementSibling
                ?.textContent
        ).toBe(PUBLICATION_ID)
        expect(within(document.body).queryByText("Tally created")).toBeNull()
    },
}

/** With the rule off, initializing creates the initialization report tally at once. */
export const InitializingAPostWithoutSignatures: Story = {
    args: {election: true, voting: true},
    play: async ({canvasElement}) => {
        await initialize(canvasElement)
        const message = await within(document.body).findByText("Tally created")
        await waitFor(() => expect(message).toBeVisible())
        expect(signingApi.getRequest).not.toHaveBeenCalled()
    },
}

/** The event's Publish has no initialization: that is a Post's. */
export const EventLevelHasNoInitialization: Story = {
    args: {voting: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByRole("button", {name: "Stop Voting"})).toBeVisible()
        expect(canvas.queryByRole("button", {name: "Generate Initialization Report"})).toBeNull()
    },
}

/** VOTE-FREEZE: an event-wide Start lists the Posts it left closed, with why. */
export const EventStartExplainsClosedPosts: Story = {
    args: {voting: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Start Voting"}))
        await userEvent.click(
            await within(document.body).findByRole("menuitem", {name: "Start Online Voting"})
        )
        await confirm()
        await waitFor(() =>
            expect(
                boundary.calls.filter(({name}) => name === "UpdateEventVotingStatus")
            ).toHaveLength(1)
        )
        // The confirmation dialog hides the page from assistive technology until it closes.
        await waitFor(() => expect(within(document.body).queryByRole("dialog")).toBeNull())
        const title = await canvas.findByText("Some elections stay closed")
        const alert = title.closest("[role=alert]") as HTMLElement
        await expect(title).toBeVisible()
        await expect(
            within(alert).getByText(
                "Madrid Post stays closed: its voting has closed and Seal at close makes closing final."
            )
        ).toBeVisible()
        await userEvent.click(within(alert).getByRole("button", {name: "Dismiss"}))
        await waitFor(() => expect(canvas.queryByText("Some elections stay closed")).toBeNull())
    },
}
