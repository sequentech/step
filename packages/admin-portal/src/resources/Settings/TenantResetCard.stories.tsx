// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import {AdminStoryProvider, graphqlBoundary, TENANT_ID} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {IPermissions} from "@/types/keycloak"
import {PENDING_RESET_KEY, TenantResetCard, type TenantResetPreview} from "./TenantResetCard"

enum EResetStory {
    READY = "READY",
    BALLOTS = "BALLOTS",
    UNFINISHED = "UNFINISHED",
    TENANTS = "TENANTS",
    BLOCKED = "BLOCKED",
}

interface Scenario {
    preview: EResetStory
    /** The admin signed in with Gold less than a minute ago. */
    gold: boolean
    /** The signed-in admin's profile has loaded: a reset waiting for Gold is saved for them. */
    profile?: boolean
    reauthWithGold: (url: string, forceFresh?: boolean) => Promise<void>
}

const preview = (over: Partial<TenantResetPreview> = {}): TenantResetPreview => ({
    enabled: true,
    has_baseline: true,
    baseline_captured_at: "2026-11-28 09:00:00+00",
    resetting: false,
    election_events: [{id: "33333333-3333-4333-8333-333333333333", name: "General election"}],
    rows: {election_event: 1, election: 2, area: 4},
    cast_ballots: 0,
    sealed_ballots: 0,
    refusals: [],
    erase_ballots_phrase: "ERASE BALLOTS",
    confirmation_phrase: "RESET",
    ...over,
})

const named = (id: string, name: string, alias?: string, suffix?: string) => ({
    id,
    presentation: {i18n: {en: {name, ...(alias ? {alias} : {})}}},
    ...(suffix ? {labels: {display_name_suffix_i18n: {en: suffix}}} : {}),
})
const OFFICIAL = named("99999999-9999-4999-8999-999999999991", "General Election 2028", "GE 2028")
const FINAL_TEST = named(
    "99999999-9999-4999-8999-999999999992",
    "General Election 2028",
    "GE 2028",
    "(Final Test)"
)

const PREVIEWS: Record<EResetStory, TenantResetPreview> = {
    [EResetStory.READY]: preview(),
    [EResetStory.BALLOTS]: preview({
        cast_ballots: 12,
        refusals: [{kind: "ballots", cast: 12, sealed: 0, overridable: true}],
    }),
    [EResetStory.UNFINISHED]: preview({resetting: true}),
    [EResetStory.BLOCKED]: preview({
        election_events: [
            {id: OFFICIAL.id, name: "General Election 2028"},
            {id: FINAL_TEST.id, name: "General Election 2028"},
            {id: "99999999-9999-4999-8999-999999999993", name: "General Election 2028"},
        ],
        rows: {election_event: 3, election: 6, area: 12},
        cast_ballots: 1,
        sealed_ballots: 2,
        refusals: [
            {
                kind: "voting_open",
                election_event_id: FINAL_TEST.id,
                election_event: FINAL_TEST,
                elections: [named("aaaaaaaa-0000-4000-8000-000000000001", "Senator", "Senators")],
            },
            {
                kind: "ballots",
                cast: 1,
                sealed: 2,
                overridable: false,
                elections: [
                    {
                        election_event: FINAL_TEST,
                        election: named(
                            "aaaaaaaa-0000-4000-8000-000000000001",
                            "Senator",
                            "Senators"
                        ),
                        cast: 1,
                        sealed: 1,
                    },
                    {
                        election_event: FINAL_TEST,
                        election: named(
                            "aaaaaaaa-0000-4000-8000-000000000002",
                            "Party-list",
                            "Party-list"
                        ),
                        cast: 0,
                        sealed: 1,
                    },
                ],
            },
        ],
    }),
    [EResetStory.TENANTS]: preview({
        other_tenants: [
            {
                id: "44444444-4444-4444-8444-444444444444",
                slug: "embassy-tokyo",
                election_events: [{id: "55555555-5555-4555-8555-555555555555", name: "Tokyo"}],
                rows: 120,
                cast_ballots: 0,
                sealed_ballots: 0,
                refusals: [],
            },
            {
                id: "66666666-6666-4666-8666-666666666666",
                slug: "embassy-seoul",
                election_events: [{id: "77777777-7777-4777-8777-777777777777", name: "Seoul"}],
                rows: 90,
                cast_ballots: 0,
                sealed_ballots: 0,
                refusals: [
                    {
                        kind: "voting_open",
                        election_event_id: "77777777-7777-4777-8777-777777777777",
                    },
                ],
            },
        ],
    }),
}

const meta = {
    title: "Admin/Settings/TenantResetCard",
    component: TenantResetCard,
    args: {
        preview: EResetStory.READY,
        gold: true,
        profile: true,
        reauthWithGold: fn(async () => {}),
    },
    argTypes: {
        preview: {control: "inline-radio", options: Object.values(EResetStory)},
        reauthWithGold: {table: {disable: true}},
    },
    render: (args) => (
        <AdminStoryProvider
            boundary={graphqlBoundary({
                TenantResetPreview: () => ({
                    data: {tenant_reset_preview: PREVIEWS[args.preview]},
                }),
            })}
            roles={[IPermissions.TENANT_RESET]}
            auth={{
                isGoldUser: () => args.gold,
                reauthWithGold: args.reauthWithGold,
                userId: args.profile ? "88888888-8888-4888-8888-888888888888" : "",
            }}
        >
            <TenantResetCard tenantId={TENANT_ID} />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const openDialog = async (canvasElement: HTMLElement, button: string) => {
    const open = within(canvasElement).getByRole("button", {name: button})
    // It waits for the preview.
    await waitFor(() => expect(open).toBeEnabled())
    await userEvent.click(open)
    return within(await within(document.body).findByRole("dialog"))
}

export const Ready: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    play: async ({canvasElement}) => {
        const dialog = await openDialog(canvasElement, "Reset tenant…")
        const summary = await dialog.findByText(/This deletes 1 election event/)
        // The dialog fades in, so its text becomes visible a moment after it mounts.
        await waitFor(() => expect(summary).toBeVisible())
        const confirm = dialog.getByRole("button", {name: "Reset tenant"})
        await expect(confirm).toBeDisabled()
        await userEvent.type(dialog.getByRole("textbox", {name: "Type RESET to confirm"}), "RESET")
        await expect(confirm).toBeEnabled()
    },
}

export const VerifyWithGold: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    args: {gold: false},
    play: async ({canvasElement, args}) => {
        const dialog = await openDialog(canvasElement, "Reset tenant…")
        await expect(
            await dialog.findByText(/Resetting asks you to verify with Gold/)
        ).toBeInTheDocument()
        await userEvent.type(dialog.getByRole("textbox", {name: "Type RESET to confirm"}), "RESET")
        const verify = dialog.getByRole("button", {name: "Verify with Gold and reset"})
        await expect(verify).toBeEnabled()
        await userEvent.click(verify)
        await waitFor(() => expect(args.reauthWithGold).toHaveBeenCalledOnce())
        await expect(args.reauthWithGold).toHaveBeenCalledWith(
            expect.stringContaining("tabId=configuration-package"),
            true
        )
        // The confirmation waits for the Gold return; no later story may find it.
        window.sessionStorage.removeItem(PENDING_RESET_KEY)
    },
}

export const VerifyWithGoldWaitsForProfile: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    args: {gold: false, profile: false},
    play: async ({canvasElement, args}) => {
        const dialog = await openDialog(canvasElement, "Reset tenant…")
        await expect(
            await dialog.findByText(/Resetting asks you to verify with Gold/)
        ).toBeInTheDocument()
        await userEvent.type(dialog.getByRole("textbox", {name: "Type RESET to confirm"}), "RESET")
        // Until the admin is known, a reset waiting for Gold can't be saved for them.
        await expect(
            dialog.getByRole("button", {name: "Verify with Gold and reset"})
        ).toBeDisabled()
        expect(args.reauthWithGold).not.toHaveBeenCalled()
        expect(window.sessionStorage.getItem(PENDING_RESET_KEY)).toBeNull()
    },
}

export const BallotsToErase: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    args: {preview: EResetStory.BALLOTS},
    play: async ({canvasElement}) => {
        const dialog = await openDialog(canvasElement, "Reset tenant…")
        await userEvent.type(dialog.getByRole("textbox", {name: "Type RESET to confirm"}), "RESET")
        const confirm = dialog.getByRole("button", {name: "Reset tenant"})
        await expect(confirm).toBeDisabled()
        await userEvent.type(
            dialog.getByRole("textbox", {name: /To erase them too, type ERASE BALLOTS/}),
            "ERASE BALLOTS"
        )
        await expect(confirm).toBeEnabled()
    },
}

export const Blocked: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    args: {preview: EResetStory.BLOCKED, gold: false},
    play: async ({canvasElement}) => {
        const dialog = await openDialog(canvasElement, "Reset tenant…")
        const refusals = dialog.getByTestId("tenant-reset-refusals")
        await expect(refusals).toHaveTextContent("GE 2028 (Final Test)")
        await expect(refusals).toHaveTextContent("Senators")
        await userEvent.type(dialog.getByRole("textbox", {name: "Type RESET to confirm"}), "RESET")
        await expect(
            dialog.getByRole("button", {name: "Verify with Gold and reset"})
        ).toBeDisabled()
    },
}

export const Unfinished: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    args: {preview: EResetStory.UNFINISHED},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByTestId("tenant-reset-unfinished")).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Finish the reset…"})).toBeVisible()
    },
}

export const AdministrationTenant: Story = {
    parameters: {widgets: ["TenantResetCardFor"]},
    args: {preview: EResetStory.TENANTS},
    play: async ({canvasElement}) => {
        const dialog = await openDialog(canvasElement, "Reset tenant…")
        const listed = await dialog.findByTestId("tenant-reset-other-tenants")
        await waitFor(() => expect(listed).toBeVisible())
        await expect(listed).toHaveTextContent(/Delete embassy-tokyo: 1 election event/)
        await expect(listed).toHaveTextContent(/Can't be deleted now: Voting is open in Seoul/)
        // Keeping the other tenants needs nothing more.
        await userEvent.type(dialog.getByRole("textbox", {name: "Type RESET to confirm"}), "RESET")
        const confirm = dialog.getByRole("button", {name: "Reset tenant"})
        await expect(confirm).toBeEnabled()
        // Deleting one takes its slug too.
        await userEvent.click(dialog.getByRole("checkbox", {name: /Delete embassy-tokyo/}))
        await expect(confirm).toBeDisabled()
        await userEvent.type(
            dialog.getByRole("textbox", {name: "Type embassy-tokyo to delete this tenant"}),
            "embassy-tokyo"
        )
        await expect(confirm).toBeEnabled()
    },
}
