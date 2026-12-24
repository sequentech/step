// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
// "Lock down now" / "End lockdown now": after a confirmation, schedules the
// event-wide lockdown transition at the current instant (meta#15671).
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {eventRecord} from "@/__stories__/fixtures"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {IPermissions} from "@/types/keycloak"
import {LockdownNowButton} from "./LockdownNowButton"

const REFUSAL = "Synthetic lockdown refused"

interface Scenario {
    /** Whether the event is in lockdown now. */
    locked: boolean
    archived: boolean
    /** The signed-in user's roles. */
    roles: string[]
    /** Shows it as an icon of the Publish toolbar. */
    iconOnly?: boolean
    /** How the scheduler answers. */
    answer: "scheduled" | "refused"
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

const meta = {
    title: "Admin/Election event/LockdownNowButton",
    component: LockdownNowButton,
    args: {
        locked: false,
        archived: false,
        roles: [IPermissions.SCHEDULED_EVENT_WRITE],
        answer: "scheduled",
    },
    argTypes: {answer: {control: "inline-radio", options: ["scheduled", "refused"]}},
    beforeEach: async ({args}) => {
        data = resourceBoundary({})
        graphql = graphqlBoundary(
            {
                ManageElectionDates: () => ({
                    data: {
                        manage_election_dates: {
                            error_msg: args.answer === "refused" ? REFUSAL : null,
                        },
                    },
                }),
            },
            {schema: true}
        )
        await graphql.ready
    },
    render: ({locked, archived, roles, iconOnly}) => (
        <AdminStoryProvider boundary={graphql} dataProvider={data.provider} roles={roles}>
            <div data-testid="lockdown-now">
                <LockdownNowButton
                    event={
                        eventRecord(undefined, {
                            is_archived: archived,
                        }) as Sequent_Backend_Election_Event
                    }
                    locked={locked}
                    iconOnly={iconOnly}
                />
            </div>
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const now = (key: string) => String(i18n.t(`electionEventScreen.field.lockdownState.now.${key}`))
const scheduled = () => graphql.calls.filter(({name}) => name === "ManageElectionDates")

async function notified(message: string) {
    const notice = await within(document.body).findByText(message, {
        selector: ".MuiSnackbarContent-message",
    })
    await waitFor(() => expect(notice).toBeVisible())
}

/** Opens the confirmation, which sends nothing yet, and accepts it. */
async function confirmNow(canvasElement: HTMLElement, action: "start" | "end") {
    await userEvent.click(within(canvasElement).getByRole("button", {name: now(action)}))
    const dialog = await within(document.body).findByRole("dialog")
    await expect(dialog).toHaveTextContent(now(`${action}Confirm`))
    expect(scheduled()).toEqual([])
    const before = Date.now()
    await userEvent.click(within(dialog).getByRole("button", {name: now(`${action}Ok`)}))
    await waitFor(() => expect(scheduled()).toHaveLength(1))
    const [call] = scheduled()
    const at = Date.parse(String(call.variables.scheduledDate))
    expect(at).toBeGreaterThanOrEqual(before)
    expect(at).toBeLessThanOrEqual(Date.now())
    return call
}

export const LockDownNow: Story = {
    play: async ({canvasElement}) => {
        expect(within(canvasElement).queryByRole("button", {name: now("end")})).toBeNull()
        const call = await confirmNow(canvasElement, "start")
        expect(call.variables).toEqual({
            electionEventId: EVENT_ID,
            electionId: null,
            eventProcessor: "START_LOCKDOWN_PERIOD",
            scheduledDate: expect.any(String),
        })
        expect(call.headers).toEqual({"x-hasura-role": IPermissions.SCHEDULED_EVENT_WRITE})
        await notified(now("startScheduled"))
        expect(graphql.unexpected).toEqual([])
    },
}

export const EndLockdownNow: Story = {
    args: {locked: true},
    play: async ({canvasElement}) => {
        expect(within(canvasElement).queryByRole("button", {name: now("start")})).toBeNull()
        const call = await confirmNow(canvasElement, "end")
        expect(call.variables).toEqual({
            electionEventId: EVENT_ID,
            electionId: null,
            eventProcessor: "END_LOCKDOWN_PERIOD",
            scheduledDate: expect.any(String),
        })
        await notified(now("endScheduled"))
    },
}

/** On the Publish toolbar it is an icon, and it still asks for confirmation. */
export const LockDownNowFromTheToolbar: Story = {
    args: {iconOnly: true},
    play: async ({canvasElement}) => {
        const button = within(canvasElement).getByRole("button", {name: now("start")})
        expect(button).toHaveTextContent("")
        const call = await confirmNow(canvasElement, "start")
        expect(call.variables.eventProcessor).toBe("START_LOCKDOWN_PERIOD")
        await notified(now("startScheduled"))
    },
}

export const CancelSchedulesNothing: Story = {
    play: async ({canvasElement}) => {
        await userEvent.click(within(canvasElement).getByRole("button", {name: now("start")}))
        const dialog = await within(document.body).findByRole("dialog")
        await userEvent.click(
            within(dialog).getByRole("button", {name: String(i18n.t("common.label.cancel"))})
        )
        await waitFor(() => expect(within(document.body).queryByRole("dialog")).toBeNull())
        expect(scheduled()).toEqual([])
    },
}

/** The scheduler's refusal is shown as it is. */
export const SchedulerRefuses: Story = {
    args: {locked: true, answer: "refused"},
    play: async ({canvasElement}) => {
        await confirmNow(canvasElement, "end")
        await notified(REFUSAL)
    },
}

/** Without scheduled-event-write there is nothing to press. */
export const WithoutSchedulePermission: Story = {
    args: {roles: []},
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByTestId("lockdown-now")).toBeEmptyDOMElement()
        expect(scheduled()).toEqual([])
    },
}

/** An archived event can't be locked down or released. */
export const ArchivedEvent: Story = {
    args: {archived: true},
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByTestId("lockdown-now")).toBeEmptyDOMElement()
        expect(scheduled()).toEqual([])
    },
}
