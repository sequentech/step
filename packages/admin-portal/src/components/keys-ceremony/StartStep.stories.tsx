// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, within} from "storybook/test"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_TRUSTEE} from "@/__stories__/storyAuth"
import {
    IExecutionStatus,
    IKeysCeremonyExecutionStatus as EStatus,
    IKeysCeremonyTrusteeStatus as TStatus,
} from "@/services/KeyCeremony"
import {ETrusteeKeysCustody} from "@/types/ceremonies"
import {EStoryPermissions} from "../../../../ui-essentials/.storybook/globals"
import {StartStep} from "./StartStep"
import {ceremony} from "./__stories__/KeysCeremonyFixture"

interface Scenario {
    /** How the ceremony keeps the trustees' keys; self-held trustees carry no marker. */
    custody: ETrusteeKeysCustody
    goNext: () => void
    goBack: () => void
}

let graphql: ReturnType<typeof graphqlBoundary>

const currentCeremony = (custody: ETrusteeKeysCustody) => {
    const keysCeremony = ceremony(EStatus.IN_PROGRESS, [
        TStatus.KEY_GENERATED,
        TStatus.KEY_GENERATED,
        TStatus.KEY_GENERATED,
    ])
    const status: IExecutionStatus = keysCeremony.status
    return {
        ...keysCeremony,
        status: {
            ...status,
            trustees: status.trustees.map((trustee) =>
                custody === ETrusteeKeysCustody.HSM_SEALED
                    ? {...trustee, keys_custody: custody}
                    : trustee
            ),
        },
    }
}

const meta = {
    title: "Admin/Keys ceremony/StartStep",
    component: StartStep,
    args: {custody: ETrusteeKeysCustody.SELF_HELD, goNext: fn(), goBack: fn()},
    argTypes: {
        custody: {control: "inline-radio", options: Object.values(ETrusteeKeysCustody)},
    },
    beforeEach: async () => {
        graphql = graphqlBoundary({}, {schema: true})
        await graphql.ready
    },
    render: ({custody, goNext, goBack}) => (
        <AdminStoryProvider boundary={graphql} role={EStoryPermissions.TRUSTEE}>
            <StartStep currentCeremony={currentCeremony(custody)} goNext={goNext} goBack={goBack} />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

export const Populated: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("heading", {name: "Trustee Key Ceremony"})).toBeVisible()
        // The signed-in trustee is named in bold.
        await expect(canvas.getByText(STORY_TRUSTEE, {selector: "strong"})).toBeVisible()
        expect(canvas.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
            "Download the custody file.",
            "Keep copies of your custody file. Trustee recovery backups are managed separately.",
            "Upload the saved custody file. Your server or browser trustee creates a signed custody proof; complete any required approval signature.",
        ])
        expect(args.goNext).not.toHaveBeenCalled()
        expect(graphql.calls).toEqual([])
    },
}

export const Sealed: Story = {
    args: {custody: ETrusteeKeysCustody.HSM_SEALED},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByRole("heading", {name: "Trustee Key Ceremony"})).toBeVisible()
        expect(canvas.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
            "Download the sealed keys file.",
            "Keep two copies of the sealed keys file in separate safe places.",
            "Upload it back and sign in again with your password and authenticator code; your trustee server opens the keys and creates a signed custody proof. Complete any required approval signature.",
        ])
        expect(args.goNext).not.toHaveBeenCalled()
        expect(graphql.calls).toEqual([])
    },
}

export const Next: Story = {
    play: async ({canvasElement, args}) => {
        await userEvent.click(within(canvasElement).getByRole("button", {name: "Next"}))
        expect(args.goNext).toHaveBeenCalledTimes(1)
        expect(args.goBack).not.toHaveBeenCalled()
    },
}

export const Back: Story = {
    play: async ({canvasElement, args}) => {
        await userEvent.click(within(canvasElement).getByRole("button", {name: "Back"}))
        expect(args.goBack).toHaveBeenCalledTimes(1)
        expect(args.goNext).not.toHaveBeenCalled()
    },
}
