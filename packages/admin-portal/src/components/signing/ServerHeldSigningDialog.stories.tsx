// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {ISigningApi, ISigningPanelData} from "@/lib/signing/api"
import {SigningAction, SigningRequestStatus} from "@/lib/signing/types"
import {SERVER_HELD_SIGNING_RESUME_KEY} from "@/services/serverHeldSigningStepUp"
import {ServerHeldSigningDialog} from "./ServerHeldSigningDialog"
import {
    fakeApi,
    makePanel,
    MARIA,
    memoryStorage,
    REQUEST_ID,
    signedInAs,
} from "./__stories__/fixtures"

interface Scenario {
    /** Whether the member's last step-up sign-in is recent enough. */
    fresh: boolean
    onClose: () => void
    onSigned: () => void
}

let data: ISigningPanelData
let api: ISigningApi
let storage: Storage
let reauth: (redirectUri: string) => Promise<void>

const meta = {
    title: "Admin/Signing/ServerHeldSigningDialog",
    component: ServerHeldSigningDialog,
    args: {fresh: true, onClose: fn(), onSigned: fn()},
    beforeEach: async () => {
        data = await makePanel({action: SigningAction.CloseVoting, subject: {}, required: 2})
        api = {
            ...fakeApi(data),
            approveServerHeld: fn(async () => ({
                status: SigningRequestStatus.Waiting,
                count: 1,
                required: 2,
            })),
        }
        storage = memoryStorage()
        reauth = fn(async () => undefined)
    },
    render: ({fresh, onClose, onSigned}) => (
        <AdminStoryProvider
            boundary={graphqlBoundary({})}
            auth={{
                ...signedInAs(MARIA),
                hasFreshServerHeldSigningStepUp: () => fresh,
                spendServerHeldSigningStepUp: () => true,
                reauthForServerHeldSigning: reauth,
            }}
        >
            <ServerHeldSigningDialog
                data={data}
                api={api}
                storage={storage}
                onClose={onClose}
                onSigned={onSigned}
            />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const openDialog = async () =>
    within(await within(document.body).findByRole("dialog", {name: /^Sign the /}))

export const SignsWithTheServerHeldKey: Story = {
    play: async ({args}) => {
        const dialog = await openDialog()
        const sign = dialog.getByRole("button", {name: "Sign"})
        await waitFor(() => expect(sign).toBeEnabled())
        await userEvent.click(sign)
        await waitFor(() => expect(dialog.getByRole("status")).toBeVisible())
        await expect(dialog.getByText("1 of 2 signatures.")).toBeVisible()
        await expect(api.approveServerHeld).toHaveBeenCalledTimes(1)
        await expect(api.approveServerHeld).toHaveBeenCalledWith(REQUEST_ID)
        await expect(args.onSigned).toHaveBeenCalledTimes(1)
        await expect(reauth).not.toHaveBeenCalled()
    },
}

export const SignsInAgainBeforeSigning: Story = {
    args: {fresh: false},
    play: async () => {
        const dialog = await openDialog()
        const sign = dialog.getByRole("button", {name: "Sign"})
        await waitFor(() => expect(sign).toBeEnabled())
        await userEvent.click(sign)
        await expect(await dialog.findByRole("button", {name: "Signing in…"})).toBeDisabled()
        await expect(reauth).toHaveBeenCalledWith(window.location.href)
        await expect(storage.getItem(SERVER_HELD_SIGNING_RESUME_KEY)).toContain(REQUEST_ID)
        await expect(api.approveServerHeld).not.toHaveBeenCalled()
    },
}

export const SignsADocumentByItsHash: Story = {
    beforeEach: async () => {
        data = await makePanel({action: SigningAction.GenerateElectionReturns, required: 3})
        api = {
            ...fakeApi(data),
            approveServerHeld: fn(async () => ({
                status: SigningRequestStatus.Waiting,
                count: 1,
                required: 3,
            })),
        }
    },
    play: async ({args}) => {
        const dialog = await openDialog()
        await waitFor(() => expect(dialog.getByTestId("signing-document")).toBeVisible())
        const sign = dialog.getByRole("button", {name: "Sign"})
        await expect(sign).toBeDisabled()
        await userEvent.click(dialog.getByRole("checkbox"))
        await waitFor(() => expect(sign).toBeEnabled())
        await userEvent.click(sign)
        await waitFor(() => expect(dialog.getByRole("status")).toBeVisible())
        await expect(api.approveServerHeld).toHaveBeenCalledWith(REQUEST_ID)
        await expect(args.onSigned).toHaveBeenCalledTimes(1)
    },
}
