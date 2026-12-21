// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useState} from "react"
import {GraphQLError} from "graphql"
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {RecordContextProvider, testDataProvider, type RaRecord} from "react-admin"
import {useQueryClient} from "@tanstack/react-query"
import {ConfigureStep} from "./ConfigureStep"
import {
    AdminStoryProvider,
    EVENT_ID,
    TENANT_ID,
    graphqlBoundary,
} from "@/__stories__/AdminStoryProvider"
import type {
    Sequent_Backend_Election,
    Sequent_Backend_Election_Event,
    Sequent_Backend_Keys_Ceremony,
} from "@/gql/graphql"

const CEREMONY_ID = "44444444-4444-4444-8444-444444444444"
const ELECTION_ID = "66666666-6666-4666-8666-666666666666"
const TRUSTEE_NAMES = ["Alice", "Bob", "Carol"]
const trustees = TRUSTEE_NAMES.map((name, index) => ({
    id: `55555555-5555-4555-8555-55555555555${index}`,
    tenant_id: TENANT_ID,
    name,
}))
const electionEvent: Sequent_Backend_Election_Event = {
    id: EVENT_ID,
    tenant_id: TENANT_ID,
    is_archived: false,
    encryption_protocol: "RistrettoCtx",
    elections: [],
    elections_aggregate: {nodes: []},
    presentation: {ceremonies_policy: "manual-ceremonies"},
}
const OTHER_EVENT_ID = "77777777-7777-4777-8777-777777777777"
const OTHER_TENANT_ID = "88888888-8888-4888-8888-888888888888"
/**
 * An election as Hasura stores it: no top-level alias or name, the translated
 * alias and name in `presentation`, and the former alias in `external_id`.
 */
const asElection = (
    id: string,
    name: string,
    scope: {tenant_id?: string; election_event_id?: string; keys_ceremony_id?: string | null} = {}
) =>
    ({
        id,
        tenant_id: TENANT_ID,
        election_event_id: EVENT_ID,
        external_id: name,
        presentation: {i18n: {en: {alias: name, name}}},
        keys_ceremony_id: null,
        ...scope,
    }) as unknown as Sequent_Backend_Election
// An election of the story's own election event, without a key ceremony yet.
const election = asElection(ELECTION_ID, "General Election")
/**
 * The elections the backend holds. Only `election` is in the ceremony's scope
 * and matches "General": the others are of another event or tenant, already
 * have a key ceremony, or do not match.
 */
const ELECTIONS = [
    election,
    asElection("66666666-6666-4666-8666-666666666601", "General Election of another event", {
        election_event_id: OTHER_EVENT_ID,
    }),
    asElection("66666666-6666-4666-8666-666666666602", "General Election of another tenant", {
        tenant_id: OTHER_TENANT_ID,
    }),
    asElection("66666666-6666-4666-8666-666666666603", "General Election with a ceremony", {
        keys_ceremony_id: CEREMONY_ID,
    }),
    asElection("66666666-6666-4666-8666-666666666604", "Regional Election"),
]

interface ElectionSearchParams {
    filter?: {
        tenant_id?: string
        election_event_id?: string
        keys_ceremony_id?: {format?: string; value?: {_is_null?: boolean}}
        _or?: {format?: string; text?: string; value?: unknown[]}
    }
}
/**
 * Answers an election search as Hasura would, from the filter alone: the
 * scope must be the story's tenant and an event, without a ceremony. The
 * picker lists its first page on open, without text (#4871); typed text must
 * come as `electionSearchFilter`'s `_or` raw query. Anything else is an
 * unexpected read, and matches nothing.
 */
function searchElections({filter}: ElectionSearchParams): Sequent_Backend_Election[] {
    const search = filter?._or
    const scoped =
        filter?.tenant_id === TENANT_ID &&
        typeof filter?.election_event_id === "string" &&
        filter?.keys_ceremony_id?.format === "hasura-raw-query" &&
        filter?.keys_ceremony_id?.value?._is_null === true
    const firstPage = search === undefined
    const typed =
        search?.format === "hasura-raw-query" &&
        Array.isArray(search.value) &&
        (search.text ?? "").trim().length > 0
    if (!scoped || !(firstPage || typed)) {
        unexpectedReads.push(`sequent_backend_election search ${JSON.stringify(filter)}`)
        return []
    }
    const text = (search?.text ?? "").trim().toLowerCase()
    // As `electionSearchQuery`'s `_or`: `external_id` ILIKE, or `presentation`
    // cast to a string ILIKE (where the translated alias and name live).
    return ELECTIONS.filter(
        (candidate) =>
            candidate.tenant_id === filter.tenant_id &&
            candidate.election_event_id === filter.election_event_id &&
            candidate.keys_ceremony_id == null &&
            [candidate.external_id ?? "", JSON.stringify(candidate.presentation ?? null)].some(
                (value) => value.toLowerCase().includes(text)
            )
    )
}

/** Drives the ambient election event page from a story's play function. */
const ambientEvent = new EventTarget()
/** Refetches the event: the same event, in a new revision. */
const refreshAmbientEvent = () => ambientEvent.dispatchEvent(new Event("refresh"))
/** Opens another election event of the tenant. */
const switchAmbientEvent = () => ambientEvent.dispatchEvent(new Event("switch"))
/**
 * The election event page the step is rendered in: the event's record is in
 * the record context, and the page passes the same event to the step.
 */
const AmbientEventRecord: React.FC<{
    event: Sequent_Backend_Election_Event
    children: (event: Sequent_Backend_Election_Event) => React.ReactNode
}> = ({event: firstEvent, children}) => {
    const [event, setEvent] = useState(firstEvent)
    const [revision, setRevision] = useState(1)
    // Shown one commit after the revision, together with any state the step
    // sets from its effects in reaction to the new record: once the story
    // reads a revision here, a reset of the step would already be rendered.
    const [shown, setShown] = useState(`${event.id}@${revision}`)
    useEffect(() => setShown(`${event.id}@${revision}`), [event.id, revision])
    useEffect(() => {
        const refresh = () => setRevision((current) => current + 1)
        const open = () => {
            setEvent((current) => ({...current, id: OTHER_EVENT_ID}))
            setRevision(1)
        }
        ambientEvent.addEventListener("refresh", refresh)
        ambientEvent.addEventListener("switch", open)
        return () => {
            ambientEvent.removeEventListener("refresh", refresh)
            ambientEvent.removeEventListener("switch", open)
        }
    }, [])
    // Each revision is a new record object, as a refetch answers.
    const record = {...event, revision}
    return (
        <RecordContextProvider value={record}>
            <span data-testid="ambient-event">{shown}</span>
            {children(event)}
        </RecordContextProvider>
    )
}
/**
 * Story-only probe of the provided QueryClient: shows `settled:N` once no
 * `resource`/`method` query is fetching, N counting their completed answers.
 * Like the ambient revision, it is shown one commit late, so any state the
 * step sets from its effects in reaction to an answer is rendered by then.
 */
const QuerySettled: React.FC<{resource: string; method: string}> = ({resource, method}) => {
    const queryClient = useQueryClient()
    const read = () => {
        const queries = queryClient.getQueryCache().findAll({queryKey: [resource, method]})
        const fetching = queries.some(({state}) => state.fetchStatus !== "idle")
        const answers = queries.reduce(
            (sum, {state}) => sum + state.dataUpdateCount + state.errorUpdateCount,
            0
        )
        return fetching ? "fetching" : `settled:${answers}`
    }
    const [snapshot, setSnapshot] = useState(read)
    const [shown, setShown] = useState(snapshot)
    useEffect(() => queryClient.getQueryCache().subscribe(() => setSnapshot(read())), [queryClient])
    useEffect(() => setShown(snapshot), [snapshot])
    return <span data-testid={`query-${resource}-${method}`}>{shown}</span>
}
/** Story-only control: refetches the trustees list through the provided QueryClient. */
const RefetchTrusteesButton: React.FC = () => {
    const queryClient = useQueryClient()
    return (
        <button
            type="button"
            onClick={() => queryClient.refetchQueries({queryKey: ["sequent_backend_trustee"]})}
        >
            Story: refetch trustees
        </button>
    )
}
const ceremony: Sequent_Backend_Keys_Ceremony = {
    id: CEREMONY_ID,
    tenant_id: TENANT_ID,
    election_event_id: EVENT_ID,
    created_at: "2026-01-01T00:00:00Z",
    last_updated_at: "2026-01-01T00:00:00Z",
    threshold: 2,
    trustee_ids: trustees.map(({id}) => id),
    keys_ceremony_trustee_ids: trustees,
    keys_ceremony_trustee_ids_aggregate: {nodes: trustees},
    execution_status: "STARTED",
    name: "All Elections",
}
// What a tenant's custom CSS may do: hide the trustees picker altogether.
const HIDE_TRUSTEES_CSS = ".keys-ceremony-trustees { display: none !important }"
/** The message of the GraphQL error the `graphql-error` outcome answers. */
const GRAPHQL_ERROR = "Keys ceremony service unavailable"

let boundary: ReturnType<typeof graphqlBoundary>
let unexpectedReads: string[]
/** While set by a play function, every read of the trustees fails. */
let trusteesDown: boolean
/** Set by a play function: the trustees later reads answer instead of the fixture. */
let trusteesLater: typeof trustees | null
let trusteeRead: ReturnType<typeof fn>
let electionRead: ReturnType<typeof fn>
let dataProvider: ReturnType<typeof testDataProvider>
type Props = React.ComponentProps<typeof ConfigureStep> & {
    outcome: "success" | "permission-error" | "graphql-error"
    /** Delays each answer of the trustees list. */
    trusteeDelayMs?: number
    /** How many reads of the trustees list fail before they succeed. */
    trusteeFailures?: number
    /** The trustees the tenant has. */
    trusteeFixture?: typeof trustees
    /** Applies the tenant CSS that hides the trustees picker. */
    hiddenTrustees?: boolean
    /** Signs in a user restricted by these permission labels. */
    permissionLabels?: string[]
    /** Renders the step inside its election event's record context, as the event page does. */
    ambientEventRecord?: boolean
}

const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

const meta = {
    title: "Admin/Keys ceremony/ConfigureStep",
    component: ConfigureStep,
    args: {
        currentCeremony: null,
        electionEvent,
        setCurrentCeremony: fn(),
        openCeremonyStep: fn(),
        goBack: fn(),
        outcome: "success",
    },
    beforeEach: ({args}) => {
        unexpectedReads = []
        trusteesDown = false
        trusteesLater = null
        trusteeRead = fn()
        electionRead = fn()
        let failures = args.trusteeFailures ?? 0
        boundary = graphqlBoundary({
            CreateKeysCeremony: () =>
                args.outcome === "graphql-error"
                    ? {errors: [new GraphQLError(GRAPHQL_ERROR)]}
                    : {
                          data: {
                              create_keys_ceremony: {
                                  keys_ceremony_id: args.outcome === "success" ? CEREMONY_ID : null,
                                  error_message:
                                      args.outcome === "permission-error"
                                          ? "permission-labels"
                                          : null,
                              },
                          },
                      },
        })
        dataProvider = testDataProvider({
            getList: async <RecordType extends RaRecord>(resource: string, params: unknown) => {
                if (resource === "sequent_backend_trustee") {
                    trusteeRead(params)
                    if (args.trusteeDelayMs) await delay(args.trusteeDelayMs)
                    if (failures > 0 || trusteesDown) {
                        failures = Math.max(0, failures - 1)
                        throw new Error("Trustees unavailable")
                    }
                    // Every read answers new records, as a refetch does.
                    const list = (trusteesLater ?? args.trusteeFixture ?? trustees).map(
                        (trustee) => ({
                            ...trustee,
                        })
                    )
                    return {data: list as unknown as RecordType[], total: list.length}
                }
                if (resource === "sequent_backend_election") {
                    electionRead(params)
                    const found = searchElections(params as ElectionSearchParams)
                    return {data: found as unknown as RecordType[], total: found.length}
                }
                unexpectedReads.push(resource)
                throw new Error(`Unexpected list: ${resource}`)
            },
            getOne: async <RecordType extends RaRecord>(
                resource: string,
                {id}: {id: string | number}
            ) => {
                if (resource === "sequent_backend_keys_ceremony" && id === CEREMONY_ID) {
                    return {data: ceremony as unknown as RecordType}
                }
                if (resource === "sequent_backend_election" && id === ELECTION_ID) {
                    electionRead({id})
                    return {data: election as unknown as RecordType}
                }
                unexpectedReads.push(`${resource}/${id}`)
                throw new Error(`Unexpected record: ${resource}/${id}`)
            },
            getMany: async <RecordType extends RaRecord>(
                resource: string,
                {ids}: {ids: Array<string | number>}
            ) => {
                if (
                    resource === "sequent_backend_election" &&
                    ids.every((id) => id === ELECTION_ID)
                ) {
                    return {data: ids.map(() => election) as unknown as RecordType[]}
                }
                unexpectedReads.push(`${resource}/${ids.join(",")}`)
                throw new Error(`Unexpected records: ${resource}/${ids.join(",")}`)
            },
        })
        const storyBoundary = boundary
        const storyUnexpectedReads = unexpectedReads
        return () => {
            expect(storyBoundary.unexpected).toEqual([])
            expect(storyUnexpectedReads).toEqual([])
        }
    },
    render: ({
        outcome: _outcome,
        trusteeDelayMs: _trusteeDelayMs,
        trusteeFailures: _trusteeFailures,
        trusteeFixture: _trusteeFixture,
        hiddenTrustees,
        permissionLabels,
        ambientEventRecord,
        ...args
    }) => (
        <AdminStoryProvider
            boundary={boundary}
            dataProvider={dataProvider}
            auth={permissionLabels ? {permissionLabels} : undefined}
        >
            {hiddenTrustees ? <style>{HIDE_TRUSTEES_CSS}</style> : null}
            <QuerySettled resource="sequent_backend_trustee" method="getList" />
            <QuerySettled resource="sequent_backend_election" method="getOne" />
            <RefetchTrusteesButton />
            {ambientEventRecord ? (
                <AmbientEventRecord event={args.electionEvent}>
                    {(event) => <ConfigureStep {...args} electionEvent={event} />}
                </AmbientEventRecord>
            ) : (
                <ConfigureStep {...args} />
            )}
        </AdminStoryProvider>
    ),
} satisfies Meta<Props>
export default meta
type Story = StoryObj<typeof meta>

/**
 * Leaves exactly `names` checked, whatever was selected before: every trustee
 * starts selected, so a trustee left out is unchecked.
 */
async function selectTrustees(canvasElement: HTMLElement, names = ["Alice", "Bob"]) {
    const canvas = within(canvasElement)
    await canvas.findByRole("checkbox", {name: TRUSTEE_NAMES[0]})
    for (const name of TRUSTEE_NAMES) {
        const checkbox = canvas.getByRole("checkbox", {name}) as HTMLInputElement
        if (checkbox.checked !== names.includes(name)) await userEvent.click(checkbox)
    }
    for (const name of TRUSTEE_NAMES) {
        const checkbox = canvas.getByRole("checkbox", {name})
        if (names.includes(name)) await expect(checkbox).toBeChecked()
        else await expect(checkbox).not.toBeChecked()
    }
}
/**
 * Checks, without clicking anything, that exactly `names` are checked and
 * counted: a selection that was reset would fail here, where
 * `selectTrustees` would quietly redo it.
 */
async function expectTrustees(canvasElement: HTMLElement, names: string[]) {
    const canvas = within(canvasElement)
    for (const name of TRUSTEE_NAMES) {
        const checkbox = canvas.getByRole("checkbox", {name})
        if (names.includes(name)) await expect(checkbox).toBeChecked()
        else await expect(checkbox).not.toBeChecked()
    }
    await expect(
        canvas.getByText(`Trustees selected: ${names.length} of ${TRUSTEE_NAMES.length}`)
    ).toBeVisible()
}
/**
 * Types into the election autocomplete as a user does and picks the search
 * result. The picker lists its first page on open and searches what is typed
 * (#4871); every read is scoped to the event's elections without a ceremony,
 * and the results are the scoped matches only.
 */
async function chooseElection(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    const combobox = canvas.getByRole("combobox")
    const listReads = () =>
        electionRead.mock.calls.filter(([params]) => params && "filter" in params)
    await userEvent.type(combobox, "General")
    await waitFor(() =>
        expect(listReads().map(([params]) => params.filter._or?.text)).toContain("General")
    )
    for (const [params] of listReads()) {
        expect(params.filter).toEqual(
            expect.objectContaining({
                tenant_id: TENANT_ID,
                election_event_id: EVENT_ID,
                keys_ceremony_id: {format: "hasura-raw-query", value: {_is_null: true}},
            })
        )
        if (params.filter._or) {
            expect(params.filter._or).toEqual(expect.objectContaining({format: "hasura-raw-query"}))
        }
    }
    const body = within(document.body)
    await waitFor(() => {
        for (const name of [
            "General Election of another event",
            "General Election of another tenant",
            "General Election with a ceremony",
            "Regional Election",
        ]) {
            expect(body.queryByRole("option", {name})).not.toBeInTheDocument()
        }
    })
    const option = await body.findByRole("option", {name: "General Election"})
    await userEvent.click(option)
    await waitFor(() => expect(combobox).toHaveValue("General Election"))
}
async function openConfirmation(canvasElement: HTMLElement) {
    await userEvent.click(within(canvasElement).getByRole("button", {name: "Create Key Ceremony"}))
    const dialog = await within(document.body).findByRole("dialog")
    await waitFor(() => expect(dialog).toBeVisible())
    return within(dialog)
}
/** Answers of `resource`'s `method` query, once it is settled. */
async function settledAnswers(canvasElement: HTMLElement, resource: string, method: string) {
    const probe = within(canvasElement).getByTestId(`query-${resource}-${method}`)
    await waitFor(() => expect(probe).toHaveTextContent(/^settled:\d+$/))
    return Number(probe.textContent!.split(":")[1])
}
/** Waits until the chosen election's read has answered and is rendered. */
async function electionAnswered(canvasElement: HTMLElement) {
    const probe = within(canvasElement).getByTestId("query-sequent_backend_election-getOne")
    await waitFor(() => expect(probe).toHaveTextContent(/^settled:[1-9]\d*$/))
}
/**
 * Refetches the trustees through the QueryClient and waits until the new
 * answer is in and rendered, without touching the selection.
 */
async function refetchTrustees(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    const answers = await settledAnswers(canvasElement, "sequent_backend_trustee", "getList")
    const reads = trusteeRead.mock.calls.length
    // `hidden`: an open dialog hides the page from the accessibility tree.
    await userEvent.click(
        canvas.getByRole("button", {name: "Story: refetch trustees", hidden: true})
    )
    await waitFor(() =>
        expect(canvas.getByTestId("query-sequent_backend_trustee-getList")).toHaveTextContent(
            `settled:${answers + 1}`
        )
    )
    expect(trusteeRead.mock.calls.length).toBe(reads + 1)
}
function assertNoRequests() {
    expect(boundary.calls).toEqual([])
    expect(boundary.unexpected).toEqual([])
    expect(unexpectedReads).toEqual([])
}

export const ManualCeremony: Story = {
    parameters: {widgets: ["ConfigureStepForEvent"]},
    play: async ({canvasElement, args}) => {
        await selectTrustees(canvasElement)
        const dialog = await openConfirmation(canvasElement)
        expect(boundary.calls).toEqual([])
        await expect(
            dialog.getByText("Are you sure you want to Create Key Ceremony?")
        ).toBeVisible()
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(args.setCurrentCeremony).toHaveBeenCalledWith(ceremony)
        expect(boundary.calls).toEqual([
            {
                name: "CreateKeysCeremony",
                variables: {
                    electionEventId: EVENT_ID,
                    threshold: 2,
                    trusteeNames: ["Alice", "Bob"],
                    electionId: null,
                    name: "All Elections",
                    isAutomaticCeremony: false,
                },
                headers: {"x-hasura-role": "admin-ceremony"},
            },
        ])
        expect(trusteeRead).toHaveBeenCalledWith(
            expect.objectContaining({
                filter: {tenant_id: TENANT_ID},
                sort: {field: "last_updated_at", order: "DESC"},
                pagination: {page: 1, perPage: 200},
            })
        )
        expect(boundary.unexpected).toEqual([])
        expect(unexpectedReads).toEqual([])
    },
}
export const AutomaticCeremony: Story = {
    args: {
        electionEvent: {
            ...electionEvent,
            presentation: {ceremonies_policy: "automated-ceremonies"},
        },
    },
    play: async ({canvasElement, args}) => {
        await selectTrustees(canvasElement)
        await userEvent.click(
            within(canvasElement).getByRole("switch", {name: "Automatic Ceremony"})
        )
        const dialog = await openConfirmation(canvasElement)
        await expect(
            dialog.getByText("Are you sure you want to Create Automatic Key Ceremony?")
        ).toBeVisible()
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls[0].variables).toEqual({
            electionEventId: EVENT_ID,
            threshold: 2,
            trusteeNames: ["Alice", "Bob"],
            electionId: null,
            name: "All Elections",
            isAutomaticCeremony: true,
        })
        expect(boundary.unexpected).toEqual([])
        expect(unexpectedReads).toEqual([])
    },
}

async function assertThresholdError(canvasElement: HTMLElement, threshold: string) {
    const canvas = within(canvasElement)
    await selectTrustees(canvasElement)
    const input = canvas.getByRole("spinbutton", {name: "Threshold"})
    await userEvent.clear(input)
    await userEvent.type(input, threshold)
    await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
    await expect(
        await canvas.findByText(
            `You selected threshold ${threshold} but it must be between 2 and 3.`
        )
    ).toBeVisible()
    expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
    assertNoRequests()
}
export const ThresholdBelowMinimum: Story = {
    play: async ({canvasElement}) => assertThresholdError(canvasElement, "1"),
}
export const ThresholdAboveTrusteeCount: Story = {
    play: async ({canvasElement}) => assertThresholdError(canvasElement, "4"),
}
export const TooFewSelectedTrustees: Story = {
    play: async ({canvasElement}) => {
        await selectTrustees(canvasElement, ["Alice"])
        const canvas = within(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
        await expect(
            await canvas.findByText("You selected only 1 trustee, but you must select at least 2.")
        ).toBeVisible()
        assertNoRequests()
    },
}
export const RaisedThresholdRequiresMoreTrustees: Story = {
    play: async ({canvasElement}) => {
        await selectTrustees(canvasElement)
        const canvas = within(canvasElement)
        const threshold = canvas.getByRole("spinbutton", {name: "Threshold"})
        await userEvent.clear(threshold)
        await userEvent.type(threshold, "3")
        await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
        await expect(
            await canvas.findByText("You selected only 2 trustees, but you must select at least 3.")
        ).toBeVisible()
        // Above the minimum, lowering the threshold is a way out too.
        await expect(
            canvas.getByText(
                "Select at least 3 trustees, or lower the threshold, to create the Key Ceremony."
            )
        ).toBeVisible()
        expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        assertNoRequests()
    },
}
export const PermissionLabelsFailure: Story = {
    args: {outcome: "permission-error"},
    play: async ({canvasElement, args}) => {
        await selectTrustees(canvasElement)
        const dialog = await openConfirmation(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await expect(
            await within(canvasElement).findByText(
                "Cannot create Key Ceremony: one or more permission labels are missing."
            )
        ).toBeVisible()
        expect(args.openCeremonyStep).not.toHaveBeenCalled()
        expect(boundary.calls).toHaveLength(1)
        expect(boundary.unexpected).toEqual([])
        expect(unexpectedReads).toEqual([])
    },
}
/**
 * The mutation answers a GraphQL error: the product's translated error is
 * shown with the server's message, and nothing is reported as created.
 */
export const GraphqlErrorFailure: Story = {
    args: {outcome: "graphql-error"},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await selectTrustees(canvasElement)
        const dialog = await openConfirmation(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await expect(
            await canvas.findByText(new RegExp(`^Error creating Key Ceremony: .*${GRAPHQL_ERROR}`))
        ).toBeVisible()
        expect(args.openCeremonyStep).not.toHaveBeenCalled()
        expect(args.setCurrentCeremony).not.toHaveBeenCalled()
        expect(within(document.body).queryByText("Key Ceremony created")).not.toBeInTheDocument()
        expect(boundary.calls).toEqual([
            {
                name: "CreateKeysCeremony",
                variables: {
                    electionEventId: EVENT_ID,
                    threshold: 2,
                    trusteeNames: ["Alice", "Bob"],
                    electionId: null,
                    name: "All Elections",
                    isAutomaticCeremony: false,
                },
                headers: {"x-hasura-role": "admin-ceremony"},
            },
        ])
        expect(boundary.unexpected).toEqual([])
        expect(unexpectedReads).toEqual([])
    },
}
export const CancelConfirmation: Story = {
    play: async ({canvasElement, args}) => {
        await selectTrustees(canvasElement)
        const dialog = await openConfirmation(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Cancel"}))
        await waitFor(() =>
            expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        )
        await expect(
            within(canvasElement).getByRole("heading", {name: "Create Election Event Key Ceremony"})
        ).toBeVisible()
        expect(args.openCeremonyStep).not.toHaveBeenCalled()
        assertNoRequests()
    },
}

export const ThresholdAtTrusteeCount: Story = {
    play: async ({canvasElement, args}) => {
        await selectTrustees(canvasElement, ["Alice", "Bob", "Carol"])
        const threshold = within(canvasElement).getByRole("spinbutton", {name: "Threshold"})
        await userEvent.clear(threshold)
        await userEvent.type(threshold, "3")
        const dialog = await openConfirmation(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls[0].variables).toEqual({
            electionEventId: EVENT_ID,
            threshold: 3,
            trusteeNames: ["Alice", "Bob", "Carol"],
            electionId: null,
            name: "All Elections",
            isAutomaticCeremony: false,
        })
        expect(boundary.unexpected).toEqual([])
        expect(unexpectedReads).toEqual([])
    },
}

export const FilteringKeepsSelectedTrustees: Story = {
    play: async ({canvasElement}) => {
        await selectTrustees(canvasElement)
        const canvas = within(canvasElement)
        const filter = canvas.getByRole("textbox", {name: "Filter Trustees"})
        await userEvent.type(filter, "car")
        await expect(canvas.getByText("Carol")).toBeVisible()
        expect(canvas.queryByRole("checkbox", {name: "Alice"})).not.toBeInTheDocument()
        await userEvent.click(canvas.getByRole("button", {name: "Clear value"}))
        await expect(canvas.getByRole("checkbox", {name: "Alice"})).toBeChecked()
        await expect(canvas.getByRole("checkbox", {name: "Bob"})).toBeChecked()
        await expect(canvas.getByRole("checkbox", {name: "Carol"})).not.toBeChecked()
        assertNoRequests()
    },
}

/**
 * The trustees arrive late and the tenant's CSS hides the picker: every
 * trustee is still selected, the count says so, and a user restricted by
 * permission labels creates the ceremony for the election they chose.
 */
export const HiddenPickerSelectsEveryTrustee: Story = {
    args: {
        trusteeDelayMs: 400,
        hiddenTrustees: true,
        permissionLabels: ["label-a"],
    },
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Loading trustees…")).toBeVisible()
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        expect(canvasElement.querySelector(".keys-ceremony-trustees")).not.toBeVisible()
        expect(canvas.queryByRole("checkbox", {name: "Alice"})).not.toBeInTheDocument()
        expect(
            canvas.queryByText("Select at least 2 trustees to create the Key Ceremony.")
        ).not.toBeInTheDocument()

        await chooseElection(canvasElement)

        const dialog = await openConfirmation(canvasElement)
        // The chosen election is read, and its answer settled, to name the ceremony.
        await waitFor(() => expect(electionRead).toHaveBeenCalledWith({id: ELECTION_ID}))
        await electionAnswered(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls).toEqual([
            {
                name: "CreateKeysCeremony",
                variables: {
                    electionEventId: EVENT_ID,
                    threshold: 2,
                    trusteeNames: ["Alice", "Bob", "Carol"],
                    electionId: ELECTION_ID,
                    name: "General Election",
                    isAutomaticCeremony: false,
                },
                headers: {"x-hasura-role": "admin-ceremony"},
            },
        ])
        expect(
            canvas.queryByText(
                "Choose an election: users with permission labels can't create a Key Ceremony for all elections."
            )
        ).not.toBeInTheDocument()
        expect(unexpectedReads).toEqual([])
    },
}

/**
 * An unrestricted admin whose tenant CSS hides the picker changes nothing:
 * the defaults (threshold 2, every trustee, all elections) are valid, so
 * Create is enabled at once and creates the event-wide ceremony.
 */
export const HiddenPickerUnrestrictedDefaults: Story = {
    args: {hiddenTrustees: true},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        expect(canvasElement.querySelector(".keys-ceremony-trustees")).not.toBeVisible()
        const create = canvas.getByRole("button", {name: "Create Key Ceremony"})
        await expect(create).toBeEnabled()
        const dialog = await openConfirmation(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls).toEqual([
            {
                name: "CreateKeysCeremony",
                variables: {
                    electionEventId: EVENT_ID,
                    threshold: 2,
                    trusteeNames: ["Alice", "Bob", "Carol"],
                    electionId: null,
                    name: "All Elections",
                    isAutomaticCeremony: false,
                },
                headers: {"x-hasura-role": "admin-ceremony"},
            },
        ])
        // The picker lists its first page (#4871); no election is searched or read.
        expect(
            electionRead.mock.calls.filter(([params]) => !params?.filter || params.filter._or)
        ).toEqual([])
        expect(boundary.unexpected).toEqual([])
        expect(unexpectedReads).toEqual([])
    },
}

/**
 * A refetch of the trustees, or editing the form, never resets the selection
 * the user made nor refills a cleared one; too few trustees are refused with
 * an explanation.
 */
export const RefetchKeepsDeliberateSelection: Story = {
    args: {trusteeDelayMs: 150},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const click = (name: string) => userEvent.click(canvas.getByRole("checkbox", {name}))
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        await expectTrustees(canvasElement, TRUSTEE_NAMES)

        // Only Alice is kept; a refetch must not refill Bob and Carol.
        await click("Bob")
        await click("Carol")
        await expectTrustees(canvasElement, ["Alice"])
        await refetchTrustees(canvasElement)
        await expectTrustees(canvasElement, ["Alice"])
        // The threshold is already the minimum: only selecting more helps.
        await expect(
            canvas.getByText("Select at least 2 trustees to create the Key Ceremony.")
        ).toBeVisible()
        expect(canvas.queryByText(/lower the threshold/)).not.toBeInTheDocument()
        await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
        await expect(
            await canvas.findByText("You selected only 1 trustee, but you must select at least 2.")
        ).toBeVisible()
        expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        assertNoRequests()

        // A cleared selection stays cleared.
        await click("Alice")
        await expectTrustees(canvasElement, [])
        await refetchTrustees(canvasElement)
        await expectTrustees(canvasElement, [])

        // A new choice, then a form edit, survive a refetch.
        await click("Bob")
        await click("Carol")
        await expectTrustees(canvasElement, ["Bob", "Carol"])
        const threshold = canvas.getByRole("spinbutton", {name: "Threshold"})
        await userEvent.clear(threshold)
        await userEvent.type(threshold, "2")
        await refetchTrustees(canvasElement)
        await expectTrustees(canvasElement, ["Bob", "Carol"])
        const dialog = await openConfirmation(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls[0].variables).toEqual({
            electionEventId: EVENT_ID,
            threshold: 2,
            trusteeNames: ["Bob", "Carol"],
            electionId: null,
            name: "All Elections",
            isAutomaticCeremony: false,
        })
        expect(unexpectedReads).toEqual([])
    },
}

/**
 * The step sits inside its election event's page, whose record a refetch
 * renews (same id, new revision). The form creates a ceremony and has no
 * record of its own: a refresh after the user edited or cleared the
 * selection, or chose an election, keeps their choices and the form's dirty
 * state. Another event still starts afresh, with every trustee selected.
 */
export const AmbientEventRefreshKeepsChoices: Story = {
    args: {ambientEventRecord: true, permissionLabels: ["label-a"]},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const ambient = canvas.getByTestId("ambient-event")
        const create = () => canvas.getByRole("button", {name: "Create Key Ceremony"})
        const click = (name: string) => userEvent.click(canvas.getByRole("checkbox", {name}))
        // The marker shows the revision one commit after it lands, so any
        // reset the step makes in reaction to the new record is rendered too.
        const refresh = async (revision: number) => {
            refreshAmbientEvent()
            await waitFor(() => expect(ambient).toHaveTextContent(`${EVENT_ID}@${revision}`))
        }
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        await expectTrustees(canvasElement, TRUSTEE_NAMES)

        // An edit: Alice is unchecked, and stays so.
        await click("Alice")
        await expectTrustees(canvasElement, ["Bob", "Carol"])
        await refresh(2)
        await expectTrustees(canvasElement, ["Bob", "Carol"])
        await expect(create()).toBeEnabled()

        // A cleared selection stays cleared.
        await click("Bob")
        await click("Carol")
        await expectTrustees(canvasElement, [])
        await refresh(3)
        await expectTrustees(canvasElement, [])
        await expect(create()).toBeEnabled()

        // The chosen election stays chosen.
        await click("Bob")
        await click("Carol")
        await expectTrustees(canvasElement, ["Bob", "Carol"])
        await chooseElection(canvasElement)
        await refresh(4)
        await expectTrustees(canvasElement, ["Bob", "Carol"])
        await expect(canvas.getByRole("combobox")).toHaveValue("General Election")
        await expect(create()).toBeEnabled()

        const dialog = await openConfirmation(canvasElement)
        await waitFor(() => expect(electionRead).toHaveBeenCalledWith({id: ELECTION_ID}))
        await electionAnswered(canvasElement)
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls).toEqual([
            {
                name: "CreateKeysCeremony",
                variables: {
                    electionEventId: EVENT_ID,
                    threshold: 2,
                    trusteeNames: ["Bob", "Carol"],
                    electionId: ELECTION_ID,
                    name: "General Election",
                    isAutomaticCeremony: false,
                },
                headers: {"x-hasura-role": "admin-ceremony"},
            },
        ])
        expect(unexpectedReads).toEqual([])
    },
}

/** Opening another event of the tenant mounts a fresh form, every trustee selected. */
export const AnotherEventStartsAfresh: Story = {
    args: {ambientEventRecord: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        await selectTrustees(canvasElement, ["Bob"])
        switchAmbientEvent()
        await waitFor(() =>
            expect(canvas.getByTestId("ambient-event")).toHaveTextContent(`${OTHER_EVENT_ID}@1`)
        )
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        await expectTrustees(canvasElement, TRUSTEE_NAMES)
        assertNoRequests()
    },
}

/** A failed read of the trustees says why and offers a retry. */
export const TrusteesLoadFailure: Story = {
    args: {trusteeFailures: 1},
    parameters: {widgets: ["TrusteesLoadError", "TrusteeSelectionSummary"]},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText("The trustees could not be loaded: Trustees unavailable")
        ).toBeVisible()
        expect(canvas.queryByRole("button", {name: "Create Key Ceremony"})).not.toBeInTheDocument()
        await userEvent.click(canvas.getByRole("button", {name: "Retry"}))
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        await selectTrustees(canvasElement, ["Alice", "Bob", "Carol"])
        await userEvent.click(canvas.getByRole("button", {name: "Back"}))
        expect(args.goBack).toHaveBeenCalledTimes(1)
        assertNoRequests()
    },
}

const LOAD_ERROR = "The trustees could not be loaded: Trustees unavailable"
const NOT_CURRENT =
    "The trustees could not be refreshed, so the selection can't be checked. Retry loading the trustees before creating the Key Ceremony."
/** Waits for a successful retry of the trustees to be rendered. */
async function retryTrustees(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await userEvent.click(canvas.getByRole("button", {name: "Retry"}))
    await waitFor(() => expect(canvas.queryByText(LOAD_ERROR)).not.toBeInTheDocument())
}

/**
 * A refetch of the trustees fails after they were listed: the form and the
 * user's exact choices stay, but neither submitting nor a confirmation opened
 * before the failure sends anything until a retry succeeds.
 */
export const FailedRefetchBlocksCreation: Story = {
    parameters: {widgets: ["TrusteesLoadError", "RefusedTrustees"]},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const body = within(document.body)
        await selectTrustees(canvasElement, ["Alice", "Carol"])

        // Submitting is refused while the read is failed.
        trusteesDown = true
        await refetchTrustees(canvasElement)
        await expect(await canvas.findByText(LOAD_ERROR)).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Retry"})).toBeVisible()
        await expectTrustees(canvasElement, ["Alice", "Carol"])
        await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
        await expect(await canvas.findByText(NOT_CURRENT)).toBeVisible()
        expect(body.queryByRole("dialog")).not.toBeInTheDocument()
        assertNoRequests()

        // A successful retry lifts the block and keeps the exact choice.
        trusteesDown = false
        await retryTrustees(canvasElement)
        expect(canvas.queryByText(NOT_CURRENT)).not.toBeInTheDocument()
        await expectTrustees(canvasElement, ["Alice", "Carol"])

        // A confirmation already open when a refetch fails says so, and is refused.
        const dialog = await openConfirmation(canvasElement)
        expect(dialog.queryByText(NOT_CURRENT)).not.toBeInTheDocument()
        trusteesDown = true
        await refetchTrustees(canvasElement)
        await expect(await dialog.findByText(NOT_CURRENT)).toBeVisible()
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(body.queryByRole("dialog")).not.toBeInTheDocument())
        await expect(await canvas.findByText(NOT_CURRENT)).toBeVisible()
        expect(args.openCeremonyStep).not.toHaveBeenCalled()
        assertNoRequests()

        // Once retried, the very same choice is created.
        trusteesDown = false
        await retryTrustees(canvasElement)
        await expectTrustees(canvasElement, ["Alice", "Carol"])
        expect(canvas.queryByText(NOT_CURRENT)).not.toBeInTheDocument()
        const again = await openConfirmation(canvasElement)
        expect(again.queryByText(NOT_CURRENT)).not.toBeInTheDocument()
        await userEvent.click(again.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls).toEqual([
            {
                name: "CreateKeysCeremony",
                variables: {
                    electionEventId: EVENT_ID,
                    threshold: 2,
                    trusteeNames: ["Alice", "Carol"],
                    electionId: null,
                    name: "All Elections",
                    isAutomaticCeremony: false,
                },
                headers: {"x-hasura-role": "admin-ceremony"},
            },
        ])
        expect(unexpectedReads).toEqual([])
    },
}

const CAROL_GONE =
    "These selected trustees are no longer available: Carol. Remove them and choose the trustees again."
/**
 * A refetch no longer lists a selected trustee: the open confirmation is
 * refused, the stale name is never sent, no other trustee is selected in its
 * place, and the user removes it and chooses again.
 */
export const RemovedTrusteeRequiresReselection: Story = {
    parameters: {widgets: ["TrusteeSelectionSummary"]},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const body = within(document.body)
        await selectTrustees(canvasElement, ["Alice", "Carol"])
        const dialog = await openConfirmation(canvasElement)
        trusteesLater = trustees.filter(({name}) => name !== "Carol")
        await refetchTrustees(canvasElement)
        await expect(await dialog.findByText(CAROL_GONE)).toBeVisible()
        await userEvent.click(dialog.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(body.queryByRole("dialog")).not.toBeInTheDocument())
        assertNoRequests()

        // Nobody replaces Carol, and submitting is still refused.
        expect(canvas.queryByRole("checkbox", {name: "Carol"})).not.toBeInTheDocument()
        await expect(canvas.getByRole("checkbox", {name: "Alice"})).toBeChecked()
        await expect(canvas.getByRole("checkbox", {name: "Bob"})).not.toBeChecked()
        await expect(canvas.getByText("Trustees selected: 1 of 2")).toBeVisible()
        expect(canvas.getAllByText(CAROL_GONE).length).toBeGreaterThan(0)
        await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
        await delay(200)
        expect(body.queryByRole("dialog")).not.toBeInTheDocument()
        assertNoRequests()

        // The user removes Carol, and must choose another trustee themselves.
        await userEvent.click(canvas.getByRole("button", {name: "Remove unavailable trustees"}))
        await waitFor(() => expect(canvas.queryAllByText(CAROL_GONE)).toEqual([]))
        await expect(
            canvas.getByText("Select at least 2 trustees to create the Key Ceremony.")
        ).toBeVisible()
        await expect(canvas.getByRole("checkbox", {name: "Bob"})).not.toBeChecked()
        await userEvent.click(canvas.getByRole("checkbox", {name: "Bob"}))
        const again = await openConfirmation(canvasElement)
        await userEvent.click(again.getByRole("button", {name: "Yes, Create Key Ceremony"}))
        await waitFor(() => expect(args.openCeremonyStep).toHaveBeenCalledTimes(1))
        expect(boundary.calls).toHaveLength(1)
        expect(boundary.calls[0].variables).toEqual({
            electionEventId: EVENT_ID,
            threshold: 2,
            trusteeNames: ["Alice", "Bob"],
            electionId: null,
            name: "All Elections",
            isAutomaticCeremony: false,
        })
        expect(unexpectedReads).toEqual([])
    },
}

/**
 * Fewer distinct trustees than any ceremony needs: the user is asked to add
 * or fix trustees, never to lower the threshold below the minimum.
 */
export const TooFewEligibleTrustees: Story = {
    parameters: {widgets: ["TrusteeSelectionSummary"]},
    args: {trusteeFixture: [trustees[0]]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Trustees selected: 1 of 1")).toBeVisible()
        await expect(
            canvas.getByText(
                "A Key Ceremony needs at least 2 distinct trustees, and this tenant has 1. Add trustees or give each trustee a unique name, then retry."
            )
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Retry"})).toBeVisible()
        expect(canvas.queryByText(/lower the threshold/)).not.toBeInTheDocument()
        // Creating is intentionally disabled (MUI sets `pointer-events: none`,
        // so it cannot be clicked): assert that instead of clicking.
        await expect(canvas.getByRole("button", {name: "Create Key Ceremony"})).toBeDisabled()
        expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        assertNoRequests()
    },
}

/** A tenant without trustees is told how to go on. */
export const NoTrustees: Story = {
    args: {trusteeFixture: []},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText("This tenant has no trustees. Add trustees, then retry.")
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Retry"})).toBeVisible()
        expect(canvas.queryByRole("button", {name: "Create Key Ceremony"})).not.toBeInTheDocument()
        assertNoRequests()
    },
}
