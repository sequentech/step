/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen, within} from "@testing-library/react"
import "@testing-library/jest-dom"
import {
    EMessageChannel,
    EMessagingProvider,
    EProviderApproval,
    EProviderEndpoint,
    EProviderPolicy,
    IMessagingAccount,
    IMessagingProviderDeployment,
} from "@/types/messaging"
import {SettingsMessaging} from "./SettingsMessaging"

let mockAccounts: IMessagingAccount[] = []
let mockDeployment: IMessagingProviderDeployment | undefined
let mockDeploymentUnavailable = false
const mockRefetch = jest.fn()

jest.mock("@apollo/client", () => ({
    gql: jest.fn(() => ({})),
    useMutation: () => [jest.fn()],
}))
jest.mock("@/queries/CheckMessagingAccount", () => ({CHECK_MESSAGING_ACCOUNT: {}}))
jest.mock("@/queries/DeleteMessagingAccount", () => ({DELETE_MESSAGING_ACCOUNT: {}}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("react-admin", () => ({
    useNotify: () => jest.fn(),
    useGetOne: () => ({data: undefined}),
}))
jest.mock("@/providers/AuthContextProvider", () => {
    const {createContext} = jest.requireActual("react")
    return {AuthContext: createContext({isAuthorized: () => true})}
})
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant-2"]}))
jest.mock("@/hooks/useMessagingAccounts", () => ({
    useMessagingAccounts: () => ({
        accounts: mockAccounts,
        loading: false,
        error: undefined,
        refetch: mockRefetch,
        deployment: mockDeployment,
        deploymentUnavailable: mockDeploymentUnavailable,
    }),
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        ChannelLabel: ({label}: {label: string}) => <span>{label}</span>,
        Dialog: () => null,
    }),
    {virtual: true}
)
jest.mock("./MessagingTestDialog", () => ({MessagingTestDialog: () => null}))
jest.mock("./MessagingMonthlyVolumes", () => ({MessagingMonthlyVolumes: () => null}))
// The Sent messages tab has its own tests (SentMessages/); here, only the accounts.
jest.mock("./SentMessages/MessagingTabs", () => ({
    MessagingTabs: ({accounts}: {accounts: React.ReactNode}) => accounts,
}))
// The drawer's editor, reduced to what it was given.
jest.mock("./MessagingAccountEditor", () => ({
    MESSAGING_ACCOUNT_EDITOR_TITLE: "editor-title",
    formatDate: (value: string) => value,
    MessagingAccountEditor: ({account}: {account?: IMessagingAccount}) => (
        <div data-testid="editor">
            {account?.credentials?.REPORT_PASSWORD ? "report credentials set" : "not generated"}
        </div>
    ),
}))

const viber = (overrides: Partial<IMessagingAccount> = {}): IMessagingAccount => ({
    id: "account-v",
    tenant_id: "tenant-2",
    channel: EMessageChannel.VIBER,
    provider: EMessagingProvider.VIBER_INFOBIP,
    name: "Staff Association Viber",
    sender: {
        provider: EMessagingProvider.VIBER_INFOBIP,
        base_url: "https://x.api.infobip.com",
        sender: "Staff Association",
    },
    credentials: {API_KEY: {replaced_at: "2026-09-30T10:00:00Z"}},
    limits: {allowed_calling_codes: []},
    provider_approval: EProviderApproval.PENDING,
    status: null,
    is_default: true,
    ...overrides,
})

beforeEach(() => {
    mockAccounts = []
    mockDeployment = undefined
    mockDeploymentUnavailable = false
})

it.each([
    [EProviderPolicy.ANY, EProviderEndpoint.FAKE_PROVIDER, "accountsSimulated"],
    [EProviderPolicy.FAKE_ONLY, EProviderEndpoint.PROVIDER, "forced"],
] as const)(
    "warns about simulated accounts under %s and marks the name",
    (policy, endpoint, warning) => {
        mockDeployment = {fake_provider_available: true, provider_policy: policy}
        mockAccounts = [
            viber({
                sender: {
                    provider: EMessagingProvider.VIBER_INFOBIP,
                    base_url: "https://x.api.infobip.com",
                    sender: "Staff Association",
                    provider_endpoint: endpoint,
                },
            }),
        ]
        render(<SettingsMessaging />)
        expect(screen.getByRole("alert")).toHaveTextContent(`messaging.providerChoice.${warning}`)
        const accountName = screen.getByRole("cell", {name: /Staff Association Viber/})
        expect(within(accountName).getByText("messaging.providerChoice.local")).toBeVisible()
    }
)

it("calls out channels configured for local delivery even before accounts exist", () => {
    mockDeployment = {
        fake_provider_available: true,
        provider_policy: EProviderPolicy.ANY,
        simulated_channels: [EMessageChannel.VIBER],
    }
    render(<SettingsMessaging />)
    expect(screen.getByRole("alert")).toHaveTextContent("messaging.providerChoice.forcedChannels")
})

it("reports when deployment routing could not be checked", () => {
    mockDeploymentUnavailable = true
    render(<SettingsMessaging />)
    expect(screen.getByRole("alert")).toHaveTextContent(
        "messaging.providerChoice.statusUnavailable"
    )
})

it("shows the account as the list reads it again, not as it was when the drawer opened (R4-09)", () => {
    mockAccounts = [viber()]
    const {rerender} = render(<SettingsMessaging />)
    fireEvent.click(screen.getByRole("button", {name: "messagingAccounts.action.editNamed"}))
    expect(screen.getByTestId("editor")).toHaveTextContent("not generated")
    // Report credentials were generated; the list was read again.
    mockAccounts = [
        viber({
            credentials: {
                API_KEY: {replaced_at: "2026-09-30T10:00:00Z"},
                REPORT_USERNAME: {replaced_at: "2026-10-09T10:00:00Z"},
                REPORT_PASSWORD: {replaced_at: "2026-10-09T10:00:00Z"},
            },
        }),
    ]
    rerender(<SettingsMessaging />)
    expect(screen.getByTestId("editor")).toHaveTextContent("report credentials set")
})
