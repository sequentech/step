// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {Operation} from "@apollo/client"
import {SIGNING_ACTIONS, SigningAction, SigningRequirement} from "@/lib/signing/types"
import {ProtectedActionsTab} from "./ProtectedActionsTab"
import {expiryKey, ruleOf, signaturesAccess} from "./signingSettings"
import {
    Organization,
    SIGNING_ROLES,
    SignaturesStory,
    applyOverrides,
    councilText,
    organizationOf,
    refusal,
    signingHandlers,
    signingRecords,
    type ISigningOrganization,
    type SigningRole,
} from "./__stories__/SignaturesFixture"

interface Scenario {
    organization: Organization
    role: SigningRole
    /** Whether the event is locked down. */
    lockedDown: boolean
    /** The event has published no configuration version yet. */
    beforeFirstPublication?: boolean
    /**
     * A signed rule change goes stale: the rule and its signer roles change
     * meanwhile, and the reloaded capacity answers late (sequentech/meta#15516).
     */
    staleSignedChange?: boolean
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof signingRecords>

const meta = {
    title: "Admin/Election event/Signatures/ProtectedActionsTab",
    component: ProtectedActionsTab,
    args: {organization: Organization.Overseas, role: "configurationManager", lockedDown: false},
    argTypes: {
        organization: {control: "inline-radio", options: Object.values(Organization)},
        role: {control: "select", options: Object.keys(SIGNING_ROLES)},
    },
    beforeEach: ({args}) => {
        const organization = args.beforeFirstPublication
            ? unpublished(organizationOf(args.organization))
            : organizationOf(args.organization)
        graphql = graphqlBoundary(
            args.staleSignedChange
                ? staleSignedChangeHandlers(organization)
                : signingHandlers(organization)
        )
        data = signingRecords(organization)
        return applyOverrides(organization)
    },
    render: ({role, lockedDown}) => {
        const roles = new Set<string>(SIGNING_ROLES[role])
        return (
            <SignaturesStory boundary={graphql} data={data} role={role}>
                <ProtectedActionsTab
                    electionEventId={EVENT_ID}
                    access={signaturesAccess((permission) => roles.has(permission))}
                    lockedDown={lockedDown}
                />
            </SignaturesStory>
        )
    },
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const label = (key: string, options?: Record<string, unknown>) => i18n.t(`signing.${key}`, options)

/** The organization's event before its first configuration version is published. */
const unpublished = (organization: ISigningOrganization): ISigningOrganization => ({
    ...organization,
    configVersion: 0,
    capacities: Object.fromEntries(
        Object.entries(organization.capacities).map(([action, capacity]) => [
            action,
            capacity && {...capacity, config_version: 0},
        ])
    ),
})

/** The footer's version sentence followed by who saved the rules last. */
const footer = (version: number, editor: string) =>
    new RegExp(
        `^${escapeRegExp(label("protectedActions.footerVersion", {version}))} .* ${escapeRegExp(editor)}\\.$`
    )
const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")

/** The row of an action, found by its (possibly overridden) label. */
async function actionRow(canvasElement: HTMLElement, action: string) {
    const cell = await within(canvasElement).findByText(action)
    return within(cell.closest("tr") as HTMLElement)
}

/** The cells of an action's row: action, applies to, who can sign, signatures, expiry, waiting. */
const cells = (row: ReturnType<typeof within>) =>
    row.getAllByRole("cell").map((cell: HTMLElement) => cell.textContent)

/** Each action's row shows its rule from the organization's data, not from the code. */
async function expectRules(canvasElement: HTMLElement, organization: Organization) {
    const {rules, capacities} = organizationOf(organization)
    for (const action of Object.values(SigningAction)) {
        // Design Publish applies Publish's rule, so it has no row of its own.
        if (SIGNING_ACTIONS[action].rulesFrom) continue
        const rule = ruleOf(action, rules)
        const row = await actionRow(canvasElement, label(`actions.${action}.label`))
        const [, appliesTo, whoCanSign, signatures, expires] = cells(row)
        expect(appliesTo).toBe(label(`actions.${action}.appliesTo`))
        if (rule.requirement === SigningRequirement.NotRequired) {
            expect([whoCanSign, signatures, expires]).toEqual([
                "–",
                label("protectedActions.off"),
                "–",
            ])
            continue
        }
        expect(whoCanSign).toBe(
            (capacities[action]?.roles ?? [])
                .map(({name}) => name)
                .sort()
                .join("")
        )
        if (
            action === SigningAction.ConfirmCustodyProof ||
            action === SigningAction.ContributeCustodyProof
        ) {
            expect([signatures, expires]).toEqual([label("protectedActions.eachTrustee"), "–"])
        } else {
            expect([signatures, expires]).toEqual([
                String(rule.signatures),
                label(`expiry.${expiryKey(rule.expires_minutes)}`),
            ])
        }
    }
    // Every other row is shown by now: none is Design Publish's.
    expect(
        within(canvasElement).queryByText(label(`actions.${SigningAction.PublishDesign}.label`))
    ).toBeNull()
}

export const ConfigurationManager: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expectRules(canvasElement, Organization.Overseas)
        for (const group of [
            "voting",
            "results-and-reports",
            "enrollment",
            "configuration-and-keys",
        ]) {
            await expect(canvas.getByText(label(`groups.${group}`))).toBeVisible()
        }
        // Waiting requests of the action, from the capacity route.
        const closing = await actionRow(canvasElement, label("actions.close-voting.label"))
        await expect(
            closing.getByLabelText(label("protectedActions.waitingCount", {count: 1}))
        ).toBeVisible()
        expect(canvas.queryByText(label("readOnly.chip"))).toBeNull()
        await expect(
            canvas.getByRole("button", {
                name: label("protectedActions.edit", {action: label("actions.open-voting.label")}),
            })
        ).toBeVisible()
        // The footer: the configuration version from the capacity route, and who saved last.
        const {configVersion, editor} = organizationOf(Organization.Overseas)
        await expect(await canvas.findByText(footer(configVersion, editor))).toBeVisible()
        expect(graphql.calls.find(({name}) => name === "GetSigningRules")?.headers).toEqual({
            "x-hasura-role": "signing-rules-read",
        })
    },
}

export const EditARule: Story = {
    play: async ({canvasElement}) => {
        const action = label("actions.transmit-results.label")
        await userEvent.click(
            await within(canvasElement).findByRole("button", {
                name: label("protectedActions.edit", {action}),
            })
        )
        const paper = await within(document.body).findByRole("dialog", {name: action})
        const drawer = within(paper)
        await expect(drawer.getByText(label("pendingRequests", {count: 2}))).toBeVisible()
        // Contents and fields follow the drawer's available width at every viewport.
        const content = paper.querySelector("section")!
        const contentStyle = getComputedStyle(content)
        const availableWidth =
            content.clientWidth -
            parseFloat(contentStyle.paddingLeft) -
            parseFloat(contentStyle.paddingRight)
        expect(Math.abs(content.getBoundingClientRect().width - paper.clientWidth)).toBeLessThan(1)
        for (const field of [
            drawer.getByRole("spinbutton", {name: label("rule.signaturesNeeded")}),
            drawer.getByRole("combobox", {name: label("rule.expiresAfter")}),
        ]) {
            const control = field.closest(".MuiFormControl-root")!
            expect(Math.abs(control.getBoundingClientRect().width - availableWidth)).toBeLessThan(1)
        }
        expect(paper.scrollWidth).toBeLessThanOrEqual(paper.clientWidth)
        if (window.innerWidth < 600) {
            expect(paper.clientWidth).toBe(window.innerWidth)
        }
        await userEvent.click(drawer.getByRole("button", {name: label("rule.cancel")}))
        await waitFor(() => expect(within(document.body).queryByRole("dialog")).toBeNull())
    },
}

export const Auditor: Story = {
    args: {role: "auditor"},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expectRules(canvasElement, Organization.Overseas)
        await expect(canvas.getByText(label("readOnly.chip"))).toBeVisible()
        const action = label("actions.close-voting.label")
        expect(
            canvas.queryByRole("button", {name: label("protectedActions.edit", {action})})
        ).toBeNull()
        await userEvent.click(
            canvas.getByRole("button", {name: label("protectedActions.view", {action})})
        )
        const drawer = within(await within(document.body).findByRole("dialog", {name: action}))
        await expect(drawer.getByText(label("readOnly.rules"))).toBeVisible()
        expect(drawer.queryByRole("button", {name: label("rule.save")})).toBeNull()
    },
}

export const SecondOrganization: Story = {
    args: {organization: Organization.StudentCouncil},
    play: async ({canvasElement}) => {
        const council = organizationOf(Organization.StudentCouncil)
        // Every label is the tenant's (expectRules reads them through its overrides).
        await expectRules(canvasElement, Organization.StudentCouncil)
        // The renamed action, and its Posts renamed by the one term override.
        const results = await actionRow(
            canvasElement,
            councilText("signing.actions.generate-election-returns.label")
        )
        const [, appliesTo, whoCanSign] = cells(results)
        expect(appliesTo).toContain(councilText("signing.terms.post"))
        expect(whoCanSign).toBe(
            council.capacities[SigningAction.GenerateElectionReturns]?.roles
                .map(({name}) => name)
                .sort()
                .join("")
        )
        const approval = await actionRow(
            canvasElement,
            councilText("signing.actions.approve-voter.label")
        )
        expect(cells(approval)[1]).toBe(councilText("signing.actions.approve-voter.appliesTo"))
        await expect(
            await within(canvasElement).findByText(footer(council.configVersion, council.editor))
        ).toBeVisible()
    },
}

export const LockedDown: Story = {
    args: {lockedDown: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        // Allowed to edit, but the rules belong to the configuration version now.
        await expect(await canvas.findByText(label("protectedActions.lockedDown"))).toBeVisible()
        await expect(canvas.getByText(label("readOnly.chip"))).toBeVisible()
        const action = label("actions.open-voting.label")
        expect(
            canvas.queryByRole("button", {name: label("protectedActions.edit", {action})})
        ).toBeNull()
        await userEvent.click(
            canvas.getByRole("button", {name: label("protectedActions.view", {action})})
        )
        const drawer = within(await within(document.body).findByRole("dialog", {name: action}))
        expect(drawer.queryByRole("button", {name: label("rule.save")})).toBeNull()
    },
}

export const BeforeTheFirstPublication: Story = {
    args: {beforeFirstPublication: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const {editor} = organizationOf(Organization.Overseas)
        // No "configuration version 0": the rules join the first version once it is published.
        await expect(
            await canvas.findByText(
                new RegExp(
                    `^${escapeRegExp(label("protectedActions.footerFirstVersion"))} .* ${escapeRegExp(editor)}\\.$`
                )
            )
        ).toBeVisible()
        expect(canvas.queryByText(/version 0\b/)).toBeNull()
    },
}

const STALE_ACTION = SigningAction.GenerateElectionReturns
const STALE_REQUESTS = [
    "6a3f8f0e-6a1b-4d8e-9f62-1c4b1d0e7b01",
    "6a3f8f0e-6a1b-4d8e-9f62-1c4b1d0e7b02",
]
/** Lets the reloaded capacity answer: until then it is held back. */
let releaseCapacity = () => {}

/**
 * The organization's handlers where the second apply of a signed change to
 * the election returns rule is refused as stale. From then on the rule is one
 * revision on, with one signature, and its capacity lists one more signer
 * group; the capacity answers only when released.
 */
function staleSignedChangeHandlers(organization: ISigningOrganization) {
    const base = signingHandlers(organization)
    const capacity = organization.capacities[STALE_ACTION]!
    const moved = signingHandlers({
        ...organization,
        rules: organization.rules.map((rule) =>
            rule.action === STALE_ACTION
                ? {...rule, signatures: 1, revision: rule.revision + 1}
                : rule
        ),
        capacities: {
            ...organization.capacities,
            [STALE_ACTION]: {
                ...capacity,
                roles: [
                    ...capacity.roles,
                    {id: "group-returns-auditors", name: "Returns auditors", path: "/x"},
                ],
            },
        },
    })
    const held = new Promise<void>((resolve) => (releaseCapacity = resolve))
    const answers = ["request", "conflict", "request", "saved"]
    let stale = false
    let started = 0
    return {
        ...base,
        GetSigningRules: (operation: Operation) =>
            (stale ? moved : base).GetSigningRules(operation),
        GetSigningRuleCapacities: async (operation: Operation) => {
            if (!stale) return base.GetSigningRuleCapacities(operation)
            await held
            return moved.GetSigningRuleCapacities(operation)
        },
        SigningPutRule: ({variables}: Operation) => {
            const answer = answers.shift()
            const expected = Number(variables.expected_revision)
            const none = {
                revision: null,
                cancelled: null,
                rule: null,
                short_posts: null,
                warnings: null,
                applies: null,
                outcome_changes: null,
                signing_request: null,
                expected_revision: null,
            }
            if (answer === "conflict") {
                stale = true
                return refusal({code: "conflict"})
            }
            if (answer === "request") {
                const request = {id: STALE_REQUESTS[started++], code: "GATE-1", required: 1}
                return {
                    data: {
                        signingPutRule: {
                            ...none,
                            signing_request: {...request, expires_at: null},
                            expected_revision: expected,
                        },
                    },
                }
            }
            return {
                data: {
                    signingPutRule: {
                        ...none,
                        revision: expected + 1,
                        cancelled: [],
                        rule: {...variables, revision: expected + 1},
                        short_posts: [],
                        warnings: [],
                    },
                },
            }
        },
    }
}

/**
 * sequentech/meta#15516: a stale signed change closes the drawer, which
 * reopens only once both the rule and its signer roles are read again, so a
 * late capacity can't leave old roles in the form. The reopened form shows the
 * rule as it is now; the change is signed again, bound to the new revision,
 * and sends no role change the user didn't make.
 */
export const StaleSignedChangeReopensOnBothReads: Story = {
    args: {staleSignedChange: true},
    play: async ({canvasElement}) => {
        const body = within(document.body)
        const action = label("actions.generate-election-returns.label")
        const open = () => body.findByRole("dialog", {name: action})
        const signatures = (drawer: ReturnType<typeof within>) =>
            drawer.getByRole("spinbutton", {name: label("rule.signaturesNeeded")})
        const apply = (drawer: ReturnType<typeof within>) =>
            drawer.findByRole("button", {name: label("rule.applySigned")})
        const puts = () => graphql.calls.filter(({name}) => name === "SigningPutRule")
        const ruleReads = () => graphql.calls.filter(({name}) => name === "GetSigningRules")
        // A save the gate answers with a request opens its signing panel over
        // the drawer (its request never loads here); the user closes it to
        // come back to "Apply signed change".
        const closeSigningPanel = async () => {
            const signing = within(await body.findByRole("dialog", {name: label("widget.loading")}))
            await userEvent.click(signing.getByRole("button", {name: label("widget.panel.close")}))
        }

        await userEvent.click(
            await within(canvasElement).findByRole("button", {
                name: label("protectedActions.edit", {action}),
            })
        )
        let drawer = within(await open())
        await userEvent.clear(signatures(drawer))
        await userEvent.type(signatures(drawer), "2")
        await userEvent.click(drawer.getByRole("button", {name: label("rule.save")}))
        await closeSigningPanel()
        const reads = ruleReads().length
        await userEvent.click(await apply(drawer))

        // Refused as stale: the drawer closes; the rule is read again at once,
        // but the capacity is held back, so the drawer stays closed.
        await waitFor(() => expect(body.queryByRole("dialog")).toBeNull())
        await waitFor(() => expect(ruleReads().length).toBeGreaterThan(reads))
        await new Promise((resolve) => setTimeout(resolve, 200))
        expect(body.queryByRole("dialog")).toBeNull()

        releaseCapacity()
        drawer = within(await open())
        await expect(await drawer.findByText(label("rule.refreshed"))).toBeVisible()
        await expect(signatures(drawer)).toHaveValue(1)
        expect(drawer.queryByRole("button", {name: label("rule.applySigned")})).toBeNull()

        await userEvent.clear(signatures(drawer))
        await userEvent.type(signatures(drawer), "2")
        await userEvent.click(drawer.getByRole("button", {name: label("rule.save")}))
        await closeSigningPanel()
        await userEvent.click(await apply(drawer))
        await waitFor(() => expect(puts()).toHaveLength(4))
        expect(
            puts().map(({variables}) => [
                variables.expected_revision,
                variables.signing_request_id ?? null,
                variables.roles,
            ])
        ).toEqual([
            [3, null, null],
            [3, STALE_REQUESTS[0], null],
            [4, null, null],
            [4, STALE_REQUESTS[1], null],
        ])
    },
}
