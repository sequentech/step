// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {
    AdminStoryProvider,
    EVENT_ID,
    TENANT_ID,
    graphqlBoundary,
} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS} from "@/__stories__/fixtures"
import {ITallyExecutionStatus} from "@/types/ceremonies"
import {tallySession} from "./__stories__/TallyFixture"
import {InProgressTallyAlert} from "./InProgressTallyAlert"
import {readStoryGlobals} from "../../../../ui-essentials/.storybook/globals"

interface Scenario {
    /** The execution status of the event's only tally session. */
    status: ITallyExecutionStatus
    onOpen: (tallySessionId: string) => void
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

function Fixture({onOpen}: Scenario) {
    return (
        <AdminStoryProvider boundary={graphql} dataProvider={data.provider}>
            <InProgressTallyAlert tenantId={TENANT_ID} electionEventId={EVENT_ID} onOpen={onOpen} />
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Tally/InProgressTallyAlert",
    component: InProgressTallyAlert,
    args: {status: ITallyExecutionStatus.IN_PROGRESS, onOpen: fn()},
    argTypes: {
        status: {control: "select", options: Object.values(ITallyExecutionStatus)},
        onOpen: {table: {disable: true}},
    },
    beforeEach: ({args, globals}) => {
        const {workflow} = readStoryGlobals(globals)
        graphql = graphqlBoundary({})
        data = resourceBoundary({
            sequent_backend_tally_session: [
                tallySession(workflow, {execution_status: args.status}),
            ],
        })
    },
    render: (args, {globals}) => <Fixture key={JSON.stringify(globals)} {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

export const TallyInProgress: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        const open = await canvas.findByRole("button", {name: i18n.t("tally.inProgress.open")})
        await expect(canvas.getByRole("alert")).toBeVisible()
        await userEvent.click(open)
        await expect(args.onOpen).toHaveBeenCalledWith(STORY_IDS.tallySession)
    },
}

export const TallyFinished: Story = {
    args: {status: ITallyExecutionStatus.SUCCESS},
    play: async ({canvasElement}) => {
        await waitFor(() => expect(data.calls.some((call) => call.method === "getList")).toBe(true))
        expect(within(canvasElement).queryByRole("alert")).toBeNull()
    },
}
