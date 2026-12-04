// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {testDataProvider, type RaRecord} from "react-admin"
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
// An election of the story's own election event, without a key ceremony yet.
const election = {
    id: ELECTION_ID,
    tenant_id: TENANT_ID,
    election_event_id: EVENT_ID,
    name: "General Election",
    alias: "General Election",
    keys_ceremony_id: null,
} as unknown as Sequent_Backend_Election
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

let boundary: ReturnType<typeof graphqlBoundary>
let unexpectedReads: string[]
let trusteeRead: ReturnType<typeof fn>
let electionRead: ReturnType<typeof fn>
let dataProvider: ReturnType<typeof testDataProvider>
type Props = React.ComponentProps<typeof ConfigureStep> & {
    outcome: "success" | "permission-error"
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
        trusteeRead = fn()
        electionRead = fn()
        let failures = args.trusteeFailures ?? 0
        boundary = graphqlBoundary({
            CreateKeysCeremony: () => ({
                data: {
                    create_keys_ceremony: {
                        keys_ceremony_id: args.outcome === "success" ? CEREMONY_ID : null,
                        error_message:
                            args.outcome === "permission-error" ? "permission-labels" : null,
                    },
                },
            }),
        })
        dataProvider = testDataProvider({
            getList: async <RecordType extends RaRecord>(resource: string, params: unknown) => {
                if (resource === "sequent_backend_trustee") {
                    trusteeRead(params)
                    if (args.trusteeDelayMs) await delay(args.trusteeDelayMs)
                    if (failures > 0) {
                        failures -= 1
                        throw new Error("Trustees unavailable")
                    }
                    // Every read answers new records, as a refetch does.
                    const list = (args.trusteeFixture ?? trustees).map((trustee) => ({
                        ...trustee,
                    }))
                    return {data: list as unknown as RecordType[], total: list.length}
                }
                if (resource === "sequent_backend_election") {
                    electionRead(params)
                    return {data: [election] as unknown as RecordType[], total: 1}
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
                if (resource === "sequent_backend_election" && ids.every((id) => id === ELECTION_ID)) {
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
        ...args
    }) => (
        <AdminStoryProvider
            boundary={boundary}
            dataProvider={dataProvider}
            auth={permissionLabels ? {permissionLabels} : undefined}
        >
            {hiddenTrustees ? <style>{HIDE_TRUSTEES_CSS}</style> : null}
            <ConfigureStep {...args} />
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
async function openConfirmation(canvasElement: HTMLElement) {
    await userEvent.click(within(canvasElement).getByRole("button", {name: "Create Key Ceremony"}))
    const dialog = await within(document.body).findByRole("dialog")
    await waitFor(() => expect(dialog).toBeVisible())
    return within(dialog)
}
/** Refetches the trustees as a return to the window does, and lets the answer land. */
async function refetchTrustees() {
    const reads = trusteeRead.mock.calls.length
    window.dispatchEvent(new Event("visibilitychange"))
    window.dispatchEvent(new Event("focus"))
    await waitFor(() => expect(trusteeRead.mock.calls.length).toBeGreaterThan(reads))
    await delay(100)
}
function assertNoRequests() {
    expect(boundary.calls).toEqual([])
    expect(boundary.unexpected).toEqual([])
    expect(unexpectedReads).toEqual([])
}

export const ManualCeremony: Story = {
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
            canvas.queryByText(
                "Select at least 2 trustees, or lower the threshold, to create the Key Ceremony."
            )
        ).not.toBeInTheDocument()

        await userEvent.type(canvas.getByRole("combobox"), "General")
        await userEvent.click(
            await within(document.body).findByRole("option", {name: "General Election"})
        )
        expect(electionRead).toHaveBeenCalledWith(
            expect.objectContaining({
                filter: expect.objectContaining({
                    tenant_id: TENANT_ID,
                    election_event_id: EVENT_ID,
                }),
            })
        )

        const dialog = await openConfirmation(canvasElement)
        // The chosen election is read to name the ceremony.
        await waitFor(() => expect(electionRead).toHaveBeenCalledWith({id: ELECTION_ID}))
        await delay(100)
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
 * A refetch of the trustees, or editing the form, never resets the selection
 * the user made nor refills a cleared one; too few trustees are refused with
 * an explanation.
 */
export const RefetchKeepsDeliberateSelection: Story = {
    args: {trusteeDelayMs: 150},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Trustees selected: 3 of 3")).toBeVisible()
        await selectTrustees(canvasElement, ["Alice", "Bob", "Carol"])

        await selectTrustees(canvasElement, ["Alice"])
        await refetchTrustees()
        await selectTrustees(canvasElement, ["Alice"])
        await expect(canvas.getByText("Trustees selected: 1 of 3")).toBeVisible()
        await expect(
            canvas.getByText(
                "Select at least 2 trustees, or lower the threshold, to create the Key Ceremony."
            )
        ).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Create Key Ceremony"}))
        await expect(
            await canvas.findByText("You selected only 1 trustee, but you must select at least 2.")
        ).toBeVisible()
        expect(within(document.body).queryByRole("dialog")).not.toBeInTheDocument()
        assertNoRequests()

        await selectTrustees(canvasElement, [])
        await refetchTrustees()
        await selectTrustees(canvasElement, [])
        await expect(canvas.getByText("Trustees selected: 0 of 3")).toBeVisible()

        await selectTrustees(canvasElement, ["Bob", "Carol"])
        const threshold = canvas.getByRole("spinbutton", {name: "Threshold"})
        await userEvent.clear(threshold)
        await userEvent.type(threshold, "2")
        await refetchTrustees()
        await selectTrustees(canvasElement, ["Bob", "Carol"])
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

/** A failed read of the trustees says why and offers a retry. */
export const TrusteesLoadFailure: Story = {
    args: {trusteeFailures: 1},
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
