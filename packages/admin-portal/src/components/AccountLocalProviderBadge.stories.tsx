// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {AccountLocalProviderBadge} from "./LocalProviderBadge"
import {EMessagingProvider, EProviderEndpoint, EProviderPolicy} from "@/types/messaging"

const sender = (provider_endpoint: EProviderEndpoint) => ({
    provider: EMessagingProvider.AWS_SES as const,
    provider_endpoint,
    from_address: "noreply@example.org",
})

const meta = {
    title: "Admin/Components/AccountLocalProviderBadge",
    component: AccountLocalProviderBadge,
    args: {id: "account-local-provider"},
} satisfies Meta<typeof AccountLocalProviderBadge>
export default meta
type Story = StoryObj<typeof meta>

/** Shows the badge and, on hover, why the account sends through it. */
const showsBecause = async (canvasElement: HTMLElement, reason: string) => {
    const label = within(canvasElement).getByText("Local provider")
    await expect(label).toBeVisible()
    await userEvent.hover(label)
    await expect(await within(document.body).findByText(reason)).toBeInTheDocument()
}

export const AccountChoosesTheLocalProvider: Story = {
    args: {account: {sender: sender(EProviderEndpoint.FAKE_PROVIDER)}},
    play: async ({canvasElement}) =>
        showsBecause(canvasElement, "This account is set to use the local provider."),
}

export const DeploymentForcesTheLocalProvider: Story = {
    args: {
        account: {
            sender: sender(EProviderEndpoint.PROVIDER),
            provider_deployment: {
                fake_provider_available: true,
                provider_policy: EProviderPolicy.FAKE_ONLY,
            },
        },
    },
    play: async ({canvasElement}) =>
        showsBecause(
            canvasElement,
            "This deployment is set to route all messages through the local provider."
        ),
}

export const RealProviderShowsNothing: Story = {
    args: {
        account: {
            sender: sender(EProviderEndpoint.PROVIDER),
            provider_deployment: {
                fake_provider_available: true,
                provider_policy: EProviderPolicy.ANY,
            },
        },
    },
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).queryByText("Local provider")).toBeNull()
        await expect(canvasElement.querySelector("#account-local-provider")).toBeNull()
    },
}
