// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {AdminStoryProvider, TENANT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {resourceBoundary} from "@/__stories__/resourceBoundary"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {IPermissions} from "@/types/keycloak"
import {
    EMessageAttemptState,
    EMessageChannel,
    EProviderPolicy,
    IMessagingAccount,
    IMessagingProviderDeployment,
} from "@/types/messaging"
import {SettingsMessaging} from "./SettingsMessaging"
import {TENANT_RESOURCE, settingsTenant} from "./__stories__/SettingsFixture"
import {SMS_ACCOUNT_ID, callbackUrlHandler, messagingAccounts} from "./__stories__/MessagingFixture"

type EReads = "records" | "loading" | "error"

interface Scenario {
    reads: EReads
    empty: boolean
    roles: string[]
    deployment?: IMessagingProviderDeployment | null
}

const READ_WRITE = [IPermissions.MESSAGING_ACCOUNT_READ, IPermissions.MESSAGING_ACCOUNT_WRITE]

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof resourceBoundary>

const accountsReply = (reads: EReads, accounts: IMessagingAccount[]) => () => {
    if (reads === "loading") return new Promise<never>(() => undefined)
    if (reads === "error") throw new Error("Synthetic service unavailable")
    return {data: {sequent_backend_messaging_account: accounts}}
}

const meta = {
    title: "Admin/Settings/SettingsMessaging",
    component: SettingsMessaging,
    args: {reads: "records", empty: false, roles: READ_WRITE},
    argTypes: {reads: {control: "inline-radio", options: ["records", "loading", "error"]}},
    beforeEach: async ({args}) => {
        data = resourceBoundary({[TENANT_RESOURCE]: [settingsTenant()]})
        graphql = graphqlBoundary({
            GetMessagingAccounts: accountsReply(args.reads, args.empty ? [] : messagingAccounts()),
            GetMessagingCallbackStatus: () => {
                if (args.deployment === null) throw new Error("Synthetic service unavailable")
                return {
                    data: {
                        messaging_callback_status: {
                            accounts: [],
                            fake_provider_available: false,
                            provider_policy: EProviderPolicy.ANY,
                            ...args.deployment,
                        },
                    },
                }
            },
            CheckMessagingAccount: () => ({
                data: {check_messaging_account: {status: {connected: true}}},
            }),
            TestMessagingAccount: () => ({
                data: {
                    test_messaging_account: {
                        message_id: "message-1",
                        state: EMessageAttemptState.ACCEPTED,
                        reason: null,
                    },
                },
            }),
            DeleteMessagingAccount: () => ({
                data: {delete_messaging_account: {id: SMS_ACCOUNT_ID}},
            }),
            MessagingAccountCallbackUrl: callbackUrlHandler,
            GetMessagingMonthlyVolumes: ({variables}) => ({
                data: {messaging_monthly_volumes: {month: variables.month, rows: []}},
            }),
            // The dev local provider routes aren't mounted: no Sent messages tab
            // (its stories are under Settings/Sent messages).
            MessagingFakeProviderMessages: () => {
                throw new Error("Synthetic http exception when calling webhook")
            },
        })
        await graphql.ready
    },
    render: (args) => (
        <AdminStoryProvider boundary={graphql} dataProvider={data.provider} roles={args.roles}>
            <SettingsMessaging />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const accountRow = (canvasElement: HTMLElement, name: string) =>
    within(canvasElement).findByRole("row", {name: new RegExp(name)})

export const Accounts: Story = {
    parameters: {widgets: ["ReadinessCell", "MessagingAccountList"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            canvas.getByText(/Accounts that send voters their codes and notices/)
        ).toBeVisible()
        const whatsapp = await accountRow(canvasElement, "Council WhatsApp")
        await expect(within(whatsapp).getByText("Connected")).toBeVisible()
        await expect(within(whatsapp).getAllByText("Needs provider approval")).toHaveLength(2)
        await expect(within(whatsapp).getByText("Needs approved template")).toBeVisible()
        const sms = await accountRow(canvasElement, "Council SMS")
        await expect(within(sms).getByText("The account is in the SMS sandbox.")).toBeVisible()
        await expect(within(sms).getAllByText("Needs production access").length).toBe(2)
        // An account of a removed provider, once confirmed by an administrator: unsupported.
        const partner = await accountRow(canvasElement, "Partner gateway")
        await expect(within(partner).getByText("Not connected")).toBeVisible()
        await expect(
            within(partner).getAllByText("Unsupported provider: replace this account")
        ).toHaveLength(3)
        expect(within(partner).queryByText("Ready for OTP")).toBeNull()
        expect(within(partner).queryByText("Confirmed by an administrator")).toBeNull()
        expect(within(partner).queryByRole("button", {name: /Check the connection/})).toBeNull()
        await expect(
            within(partner).getByRole("button", {name: "Delete Partner gateway"})
        ).toBeVisible()
        const messenger = await accountRow(canvasElement, "Council Page")
        await expect(within(messenger).getByText("Not checked yet")).toBeVisible()
        // Channel order: WhatsApp, Viber, Messenger, SMS, Email.
        const names = within(canvasElement)
            .getAllByRole("row")
            .slice(1)
            .map((row) => row.querySelectorAll("td")[1]?.textContent)
        await expect(names).toEqual([
            "Council WhatsApp",
            "Council Viber",
            "Partner gateway",
            "Council Page",
            "Council SMS",
            "Council email",
        ])
        expect(graphql.calls.find(({name}) => name === "GetMessagingAccounts")).toMatchObject({
            name: "GetMessagingAccounts",
            variables: {tenantId: TENANT_ID},
            headers: {"x-hasura-role": IPermissions.MESSAGING_ACCOUNT_READ},
        })
    },
}

export const ReadOnly: Story = {
    args: {roles: [IPermissions.MESSAGING_ACCOUNT_READ]},
    play: async ({canvasElement}) => {
        const row = await accountRow(canvasElement, "Council Viber")
        expect(within(row).queryByRole("button", {name: /Check the connection/})).toBeNull()
        await expect(within(row).getByRole("button", {name: "View Council Viber"})).toBeVisible()
        expect(within(canvasElement).queryByRole("button", {name: "Add account"})).toBeNull()
    },
}

export const CheckConnection: Story = {
    play: async ({canvasElement}) => {
        const row = await accountRow(canvasElement, "Council SMS")
        await userEvent.click(
            within(row).getByRole("button", {name: "Check the connection of Council SMS"})
        )
        await waitFor(() =>
            expect(
                graphql.calls
                    .map(({name}) => name)
                    .filter(
                        (name) =>
                            name !== "GetMessagingCallbackStatus" &&
                            name !== "MessagingFakeProviderMessages" &&
                            name !== "GetMessagingMonthlyVolumes"
                    )
            ).toEqual(["GetMessagingAccounts", "CheckMessagingAccount", "GetMessagingAccounts"])
        )
        expect(graphql.calls.find(({name}) => name === "CheckMessagingAccount")).toMatchObject({
            variables: {id: SMS_ACCOUNT_ID},
            headers: {"x-hasura-role": IPermissions.MESSAGING_ACCOUNT_WRITE},
        })
    },
}

export const TestMessage: Story = {
    play: async ({canvasElement}) => {
        const row = await accountRow(canvasElement, "Council SMS")
        await userEvent.click(
            within(row).getByRole("button", {name: "Send a test message from Council SMS"})
        )
        const dialog = within(await within(document.body).findByRole("dialog"))
        await userEvent.type(
            dialog.getByRole("textbox", {name: "Phone number (E.164)"}),
            "+34600000001"
        )
        await userEvent.click(dialog.getByRole("button", {name: "Send test message"}))
        await expect(await dialog.findByText("Accepted")).toBeVisible()
        await expect(dialog.getByText(/This does not mean the voter received it/)).toBeVisible()
    },
}

export const DeleteAccount: Story = {
    play: async ({canvasElement}) => {
        const row = await accountRow(canvasElement, "Council SMS")
        await userEvent.click(within(row).getByRole("button", {name: "Delete Council SMS"}))
        const dialog = within(await within(document.body).findByRole("dialog"))
        await userEvent.click(dialog.getByRole("button", {name: "Delete"}))
        await waitFor(() =>
            expect(graphql.calls.map(({name}) => name)).toContain("DeleteMessagingAccount")
        )
    },
}

export const AddAccount: Story = {
    play: async ({canvasElement}) => {
        await accountRow(canvasElement, "Council SMS")
        await userEvent.click(within(canvasElement).getByRole("button", {name: "Add account"}))
        const drawer = within(await within(document.body).findByRole("presentation"))
        await expect(await drawer.findByRole("textbox", {name: /Phone number ID/})).toBeVisible()
    },
}

export const Empty: Story = {
    args: {empty: true},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByText("No sending accounts yet.")
        ).toBeVisible()
    },
}

export const Loading: Story = {
    args: {reads: "loading"},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByRole("progressbar", {name: "Loading accounts"})
        ).toBeVisible()
    },
}

export const LoadError: Story = {
    args: {reads: "error"},
    parameters: {widgets: []},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByText("The sending accounts could not be loaded.")
        ).toBeVisible()
    },
}

export const LocalChannelPolicy: Story = {
    args: {
        deployment: {
            fake_provider_available: true,
            provider_policy: EProviderPolicy.ANY,
            simulated_channels: [EMessageChannel.SMS],
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const row = await accountRow(canvasElement, "Council SMS")
        await expect(
            await canvas.findByText("This deployment uses the local provider for SMS.")
        ).toBeVisible()
        await userEvent.hover(await within(row).findByText("Local provider"))
        await expect(await within(document.body).findByRole("tooltip")).toHaveTextContent(
            "This deployment uses the local provider for this channel"
        )
        await userEvent.unhover(within(row).getByText("Local provider"))
        await userEvent.click(within(row).getByRole("button", {name: "Edit Council SMS"}))
        const editor = within(await within(document.body).findByRole("presentation"))
        const toggle = await editor.findByRole("switch", {name: "Use the local provider"})
        await expect(toggle).toBeChecked()
        await expect(toggle).toBeDisabled()
    },
}

export const LocalBadgesAlignUnderAccountNames: Story = {
    args: {
        deployment: {
            fake_provider_available: true,
            provider_policy: EProviderPolicy.FAKE_ONLY,
        },
    },
    play: async ({canvasElement}) => {
        const badgeBounds = []
        for (const name of ["Council WhatsApp", "Council SMS"]) {
            const row = within(await accountRow(canvasElement, name))
            const account = row.getByText(name).getBoundingClientRect()
            const badge = (await row.findByText("Local provider")).closest(".MuiChip-root")!
            const bounds = badge.getBoundingClientRect()
            await expect(bounds.top).toBeGreaterThanOrEqual(account.bottom)
            badgeBounds.push(bounds)
        }
        await expect(badgeBounds[0].left).toBeCloseTo(badgeBounds[1].left)
    },
}

export const LocalPolicyStatusUnavailable: Story = {
    args: {deployment: null},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText(
                "Could not check whether this deployment requires the local provider."
            )
        ).toBeVisible()
        await expect(await accountRow(canvasElement, "Council SMS")).toBeVisible()
    },
}

export const FluidDescription: Story = {
    play: async ({canvasElement}) => {
        const intro = await within(canvasElement).findByText(
            /Accounts that send voters their codes and notices/
        )
        const container = intro.parentElement as HTMLElement
        const originalWidth = container.style.width
        try {
            for (const width of [1200, 600]) {
                container.style.width = `${width}px`
                await waitFor(() => {
                    const button = within(container).getByRole("button", {name: "Add account"})
                    const gap = parseFloat(getComputedStyle(container).columnGap)
                    expect(intro.getBoundingClientRect().right).toBeCloseTo(
                        button.getBoundingClientRect().left - gap,
                        0
                    )
                })
            }
        } finally {
            container.style.width = originalWidth
        }
    },
}
