// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, fn, userEvent, waitFor, within} from "storybook/test"
import type {Mock} from "storybook/test"
import {GraphQLError} from "graphql"
import {EVENT_ID, TENANT_ID} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {STORY_IDS, eventRecord} from "@/__stories__/fixtures"
import type {Sequent_Backend_Applications, Sequent_Backend_Election_Event} from "@/gql/graphql"
import {EStoryLocale} from "../../../../ui-essentials/.storybook/globals"
import {ViewApproval} from "./ViewApproval"
import {BOB_VOTER_ID, CAROL_VOTER_ID} from "./__stories__/ApprovalsFixture"
import {
    APPLICATION_ID,
    ApprovalsScreen,
    MANUAL_APPLICATION_ID,
    REJECTED_APPLICATION_ID,
    SECOND_APPLICATION_ID,
    graphqlCalls,
    listFilters,
    reads,
    setUpApprovals,
    type ApprovalServices,
} from "./__stories__/ApprovalsScreenFixture"

interface Scenario extends ApprovalServices {
    /** The enrollment the administrator opened. */
    applicationId: string
    /** What approving or rejecting answers. */
    decides: "done" | "already-enrolled" | "error"
    goBack: Mock<() => void>
    onViewRule: Mock<(application: Sequent_Backend_Applications) => void>
    /** The signed-in administrator's Post labels; none for an unrestricted one. */
    userLabels?: string[]
}

const meta = {
    title: "Admin/Approvals/ViewApproval",
    component: ViewApproval,
    args: {
        reads: "records",
        registry: "records",
        empty: false,
        applicationId: APPLICATION_ID,
        decides: "done",
        goBack: fn(),
        onViewRule: fn(),
    },
    argTypes: {
        reads: {control: "inline-radio", options: ["records", "loading", "error"]},
        registry: {control: "inline-radio", options: ["records", "loading", "error"]},
        decides: {control: "inline-radio", options: ["done", "already-enrolled", "error"]},
    },
    beforeEach: ({args}) =>
        setUpApprovals(args, {
            ChangeApplicationStatus: () =>
                args.decides === "error"
                    ? {errors: [new GraphQLError("Synthetic application status failure")]}
                    : {
                          data: {
                              ApplicationChangeStatus: {
                                  message: args.decides === "done" ? "Success" : null,
                                  error: args.decides === "done" ? null : "Approved_Voter",
                                  signing_request: null,
                              },
                          },
                      },
        }),
    render: ({applicationId, goBack, onViewRule, userLabels}) => (
        <ApprovalsScreen permissionLabels={userLabels}>
            <ViewApproval
                electionEventId={EVENT_ID}
                currApprovalId={applicationId}
                goBack={goBack}
                onViewRule={onViewRule}
                electionEventRecord={eventRecord() as Sequent_Backend_Election_Event}
            />
        </ApprovalsScreen>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const SEARCH = "Not in the list? Search the registry by name or email"

/**
 * What the rules decided shows in the decision row, and again in the
 * enrollment's record (a table cell, folded away until opened).
 */
const expectDecided = async (canvas: ReturnType<typeof within>, decided: string) => {
    const [row, record, ...more] = canvas.getAllByText(decided)
    expect(more).toHaveLength(0)
    expect(row.closest("td")).toBeNull()
    await expect(row).toBeVisible()
    expect(record.tagName).toBe("TD")
}

/** The enrollment once it has loaded. */
const opened = (canvasElement: HTMLElement, name: string) =>
    within(canvasElement).findByRole("heading", {name, level: 2})

const continueOn = (canvasElement: HTMLElement) =>
    userEvent.click(within(canvasElement).getByRole("button", {name: "Continue"}))

/** The step the review is on. */
const currentStep = (canvasElement: HTMLElement) =>
    within(within(canvasElement).getByRole("list", {name: "Review steps"}))
        .getAllByRole("listitem")
        .find((step) => step.getAttribute("aria-current") === "step")?.textContent

const voters = async (canvasElement: HTMLElement) =>
    within(await within(canvasElement).findByRole("radiogroup", {name: "Voters in the registry"}))

const decision = async (canvasElement: HTMLElement) =>
    within(await within(canvasElement).findByRole("radiogroup", {name: "Decide"}))

const dialog = async (name: string) => {
    const element = await within(document.body).findByRole("dialog", {name})
    await waitFor(() => expect(element).toBeVisible())
    return within(element)
}

const notified = async (message: string) => {
    const notification = await within(document.body).findByText(message)
    await waitFor(() => expect(notification).toBeVisible())
}

const statusChanges = () => graphqlCalls("ChangeApplicationStatus").map((call) => call.variables)

export const OneDetailDiffers: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(await opened(canvasElement, "Alice Example")).toBeVisible()
        await expect(
            canvas.getByText(/^alice@example\.test · Reference FHYM-ZSN0 · Applied Jan 15, 2026/)
        ).toBeVisible()
        await expect(canvas.getByText(/ · Waiting \d+ (day|days)$/)).toBeVisible()
        await expect(canvas.getByText("Needs review")).toBeVisible()
        expect(reads("getOne", "sequent_backend_applications")[0].args[1]).toMatchObject({
            id: APPLICATION_ID,
        })

        // Why the rules left it to a person, with the values of the closest registry voter.
        await expect(canvas.getByText("Why this needs a person")).toBeVisible()
        await expect(
            await canvas.findByText(
                "One detail doesn't match the registry: the date of birth is “1990-05-17” on the " +
                    "enrollment and “1990-05-07” in the registry. The approval rules ask a person " +
                    "to check this enrollment."
            )
        ).toBeVisible()
        await expectDecided(canvas, "Rule 5 of matrix version 1 · Send to a person")
        await expect(canvas.getByText("Exactly 1 detail differs")).toBeVisible()
        await expect(canvas.getByText("Embassy matches")).toBeVisible()

        // Step 1: how the identity was established, and what the applicant wrote.
        expect(currentStep(canvasElement)).toBe("1Check the identity")
        await expect(canvas.getByText("The enrollment flow verified the voter's ID")).toBeVisible()
        await expect(canvas.getByRole("row", {name: /Date of birth May 17, 1990/})).toBeVisible()
        await expect(canvas.getByRole("row", {name: /Embassy Madrid/})).toBeVisible()
        await expect(
            canvas.getByRole("row", {name: new RegExp(`Application ID ${APPLICATION_ID}`)})
        ).toBeVisible()
        await continueOn(canvasElement)

        // Step 2: the registry voters closest to the enrollment.
        expect(currentStep(canvasElement)).toBe("2Find the voter")
        const registry = await voters(canvasElement)
        const alice = await registry.findByRole("radio", {
            name: /^Alice Example.*May 7, 1990 · Madrid.*Best match · 3 of 4 details match$/,
        })
        expect(registry.getAllByRole("radio")).toHaveLength(2)
        await expect(
            canvas.getByText(
                "We looked for voters with the same first name, last name, date of birth and " +
                    "embassy. Choose the one this enrollment belongs to."
            )
        ).toBeVisible()
        await expect(
            canvas.getByRole("heading", {name: "Compared with Alice Example in the registry"})
        ).toBeVisible()
        await expect(
            canvas.getByRole("row", {name: "Date of birth May 17, 1990 May 7, 1990 Different"})
        ).toBeVisible()
        await expect(canvas.getByRole("row", {name: "Embassy Madrid Madrid Same"})).toBeVisible()
        // One lookup with every compared detail, and one leaving each of them out.
        expect(listFilters("user")).toHaveLength(5)
        expect(listFilters("user")[0]).toEqual({
            tenant_id: TENANT_ID,
            election_event_id: EVENT_ID,
            enabled: true,
            first_name: {IsLike: "Alice"},
            last_name: {IsLike: "Example"},
            attributes: {dateOfBirth: "1990-05-17", embassy: "Madrid"},
        })
        expect(listFilters("user")[3]).toMatchObject({attributes: {embassy: "Madrid"}})
        expect(listFilters("user")[3].attributes).not.toHaveProperty("dateOfBirth")
        await userEvent.click(alice)
        await continueOn(canvasElement)

        // Step 3: approving links the enrollment to the chosen voter.
        expect(currentStep(canvasElement)).toBe("3Decide")
        const verdict = await decision(canvasElement)
        await expect(verdict.getByRole("radio", {name: /^Approve/})).toBeChecked()
        await expect(
            verdict.getByText(/^Link this enrollment to Alice Example in the registry\./)
        ).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Approve enrollment"}))
        const confirmation = await dialog("Approve Alice Example?")
        await expect(confirmation.getByText("3 of 4 details match")).toBeVisible()
        await expect(confirmation.getByText("This can't be undone.")).toBeVisible()
        expect(statusChanges()).toEqual([])
        await userEvent.click(confirmation.getByRole("button", {name: "Approve"}))

        await waitFor(() =>
            expect(statusChanges()).toEqual([
                {
                    tenant_id: TENANT_ID,
                    id: APPLICATION_ID,
                    user_id: STORY_IDS.user,
                    area_id: STORY_IDS.area,
                    election_event_id: EVENT_ID,
                },
            ])
        )
        await notified("Alice Example approved. The voter has been told.")
        await waitFor(() => expect(args.goBack).toHaveBeenCalledTimes(1))
    },
}

/** Where the review's steps are drawn, relative to the list of steps and the width it has. */
const stepLayout = (list: HTMLElement) => {
    const box = list.getBoundingClientRect()
    const items = within(list).getAllByRole("listitem")
    const steps = items.map((step) => {
        const range = document.createRange()
        range.selectNodeContents(step)
        const rects = Array.from(range.getClientRects()).filter((rect) => rect.width > 0)
        return {
            left: Math.min(...rects.map((rect) => rect.left)),
            right: Math.max(...rects.map((rect) => rect.right)),
        }
    })
    const container = list.parentElement as HTMLElement
    const style = getComputedStyle(container)
    const width =
        container.getBoundingClientRect().width -
        parseFloat(style.paddingLeft) -
        parseFloat(style.paddingRight) -
        parseFloat(style.borderLeftWidth) -
        parseFloat(style.borderRightWidth)
    return {box, width, items, steps}
}

/** The steps use the whole width, in order: the first at the left, the second centered, the last at the right. */
const spansTheWidth = (list: HTMLElement) => {
    const {box, width, items, steps} = stepLayout(list)
    expect(steps).toHaveLength(3)
    expect(box.width).toBeGreaterThanOrEqual(width - 1)
    expect(Math.abs(steps[0].left - box.left)).toBeLessThanOrEqual(1)
    expect(
        Math.abs((steps[1].left + steps[1].right) / 2 - (box.left + box.right) / 2)
    ).toBeLessThanOrEqual(2)
    expect(Math.abs(steps[2].right - box.right)).toBeLessThanOrEqual(1)
    // The steps don't overlap, and no label is cut or spills out of its step.
    expect(steps[0].right).toBeLessThan(steps[1].left)
    expect(steps[1].right).toBeLessThan(steps[2].left)
    for (const item of items) {
        expect(item.scrollWidth).toBeLessThanOrEqual(item.clientWidth + 1)
    }
    expect(document.documentElement.scrollWidth).toBeLessThanOrEqual(window.innerWidth)
}

const steps = (canvasElement: HTMLElement) =>
    within(canvasElement).getByRole("list", {name: "Review steps"})

const atWidth = (width: number) => ({
    globals: {viewport: {value: `width-${width}`, isRotated: false}},
    parameters: {
        viewport: {
            options: {
                [`width-${width}`]: {
                    name: `${width}px`,
                    styles: {width: `${width}px`, height: "900px"},
                },
            },
        },
    },
})

export const TheStepsSpanTheWidth: Story = {
    ...atWidth(1280),
    play: async ({canvasElement}) => {
        await opened(canvasElement, "Alice Example")
        expect(window.innerWidth).toBe(1280)
        spansTheWidth(steps(canvasElement))
        expect(currentStep(canvasElement)).toBe("1Check the identity")
    },
}

export const TheStepsOnANarrowScreen: Story = {
    ...atWidth(360),
    play: async ({canvasElement}) => {
        await opened(canvasElement, "Alice Example")
        expect(window.innerWidth).toBe(360)
        spansTheWidth(steps(canvasElement))
        await continueOn(canvasElement)
        expect(currentStep(canvasElement)).toBe("2Find the voter")
    },
}

/** Tagalog has the longest labels of the steps. */
const inTagalog = (width: number): Story => ({
    ...atWidth(width),
    globals: {...atWidth(width).globals, locale: EStoryLocale.TAGALOG},
    play: async ({canvasElement}) => {
        let list: HTMLElement | undefined
        await waitFor(() => {
            list = within(canvasElement)
                .getAllByRole("list")
                .find((element) => element.textContent?.includes("Suriin ang pagkakakilanlan"))
            expect(list).toBeDefined()
        })
        expect(window.innerWidth).toBe(width)
        spansTheWidth(list as HTMLElement)
    },
})

export const TheStepsInTagalogAtATabletWidth = inTagalog(820)
export const TheStepsInTagalogOnANarrowScreen = inTagalog(360)

/**
 * In the portal the review sits beside the side menu, so its card can be much narrower than the
 * window: 404 px at a 820 px window, about 215 px on a phone.
 */
const inACard = (width: number, card: number, locale = EStoryLocale.TAGALOG): Story => ({
    ...inTagalog(width),
    globals: {...atWidth(width).globals, locale},
    decorators: [
        (Story) => (
            <div style={{maxWidth: `${card}px`}}>
                <Story />
            </div>
        ),
    ],
})

export const TheStepsInTagalogInATabletCard = inACard(1280, 404)
export const TheStepsInTagalogInAPhoneCard = inACard(1280, 220)

export const SeeTheRule: Story = {
    play: async ({canvasElement, args}) => {
        await opened(canvasElement, "Alice Example")
        await userEvent.click(within(canvasElement).getByRole("button", {name: "See the rule"}))
        expect(args.onViewRule).toHaveBeenCalledWith(
            expect.objectContaining({
                id: APPLICATION_ID,
                annotations: expect.objectContaining({
                    decision: expect.objectContaining({matrix_version: 1, rule: 5}),
                }),
            })
        )
    },
}

export const NoneOfTheseIsTheVoter: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        const registry = await voters(canvasElement)
        await registry.findByRole("radio", {name: /^Alice Example/})
        await userEvent.click(registry.getByRole("radio", {name: /^None of these is the voter/}))
        // Without a chosen voter there is nothing to compare with.
        await waitFor(() =>
            expect(canvas.queryByRole("heading", {name: /^Compared with/})).toBeNull()
        )
        await continueOn(canvasElement)

        // The enrollment can only be rejected, for no matching voter.
        const verdict = await decision(canvasElement)
        await expect(verdict.getByRole("radio", {name: /^Approve/})).toBeDisabled()
        await expect(
            verdict.getByText(
                "You found no matching voter, so this enrollment can only be rejected."
            )
        ).toBeVisible()
        await expect(verdict.getByRole("radio", {name: /^Reject/})).toBeChecked()
        const reasons = within(canvas.getByRole("radiogroup", {name: "Reason for rejecting"}))
        await expect(reasons.getByRole("radio", {name: /^No matching voter/})).toBeChecked()
        await expect(canvas.getByText("The voter will see")).toBeVisible()
        await expect(
            canvas.getByText(
                /^We couldn't find a voter in the registry that matches your details\./
            )
        ).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Reject enrollment"}))

        await waitFor(() =>
            expect(statusChanges()).toEqual([
                {
                    tenant_id: TENANT_ID,
                    id: APPLICATION_ID,
                    user_id: "",
                    area_id: STORY_IDS.area,
                    election_event_id: EVENT_ID,
                    rejection_reason: "no-matching-voter",
                    rejection_message: undefined,
                },
            ])
        )
        await notified("Alice Example rejected. The voter has been told.")
        await waitFor(() => expect(args.goBack).toHaveBeenCalledTimes(1))
    },
}

export const RejectWithAMessage: Story = {
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        // The steps can be opened in any order.
        await userEvent.click(canvas.getByRole("button", {name: /Decide/}))
        const verdict = await decision(canvasElement)
        await expect(
            verdict.getByText("Choose the matching voter in step 2 to approve.")
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Approve enrollment"})).toBeDisabled()
        await userEvent.click(verdict.getByRole("radio", {name: /^Reject/}))
        const reasons = within(
            await canvas.findByRole("radiogroup", {name: "Reason for rejecting"})
        )
        expect(reasons.getAllByRole("radio")).toHaveLength(4)
        await userEvent.click(reasons.getByRole("radio", {name: /^Other/}))

        // The reason Other needs a message for the voter.
        const message = await canvas.findByRole("textbox", {name: "Message to the voter"})
        await expect(
            canvas.getByText("Write a message for the voter when the reason is Other.")
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Reject enrollment"})).toBeDisabled()
        await userEvent.type(message, "  Your passport has expired.  ")
        await userEvent.click(canvas.getByRole("button", {name: "Reject enrollment"}))

        await waitFor(() =>
            expect(statusChanges()).toEqual([
                {
                    tenant_id: TENANT_ID,
                    id: APPLICATION_ID,
                    user_id: "",
                    area_id: STORY_IDS.area,
                    election_event_id: EVENT_ID,
                    rejection_reason: "other",
                    rejection_message: "Your passport has expired.",
                },
            ])
        )
        await notified("Alice Example rejected. The voter has been told.")
        await waitFor(() => expect(args.goBack).toHaveBeenCalledTimes(1))
    },
}

export const TypedByHand: Story = {
    args: {applicationId: MANUAL_APPLICATION_ID},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Carol Sample")
        await expect(
            canvas.getByText(/^The voter typed their details by hand instead of scanning an ID\./)
        ).toBeVisible()
        await expectDecided(canvas, "Rule 2 of matrix version 1 · Send to a person")
        await expect(canvas.getByText("Identity typed by hand")).toBeVisible()
        await expect(canvas.getByText("Check them face to face before approving")).toBeVisible()
        const checked = canvas.getByRole("checkbox", {
            name: "I checked the voter's ID in person or by video call, and it matches this enrollment.",
        })
        await expect(checked).not.toBeChecked()

        await continueOn(canvasElement)
        const registry = await voters(canvasElement)
        await userEvent.click(
            await registry.findByRole("radio", {
                name: /^Carol Sample.*Best match · 4 of 4 details match$/,
            })
        )
        await continueOn(canvasElement)

        // Approving waits for the face-to-face check of step 1.
        const verdict = await decision(canvasElement)
        await expect(verdict.getByRole("radio", {name: /^Approve/})).toBeDisabled()
        await expect(
            verdict.getByText("Confirm the face-to-face check in step 1 to approve.")
        ).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Approve enrollment"})).toBeDisabled()
        await userEvent.click(
            canvas.getByRole("button", {
                name: /Check the identity.*Face-to-face check not confirmed yet/,
            })
        )
        await userEvent.click(checked)
        await userEvent.click(canvas.getByRole("button", {name: /Decide/}))
        await expect(
            canvas.getByRole("button", {
                name: /Check the identity.*Face-to-face check confirmed/,
            })
        ).toBeVisible()
        await waitFor(() => expect(verdict.getByRole("radio", {name: /^Approve/})).toBeChecked())
        await userEvent.click(canvas.getByRole("button", {name: "Approve enrollment"}))

        const confirmation = await dialog("Approve Carol Sample?")
        await expect(
            confirmation.getByText("You checked the voter's ID face to face.")
        ).toBeVisible()
        await userEvent.click(confirmation.getByRole("button", {name: "Approve"}))
        await waitFor(() =>
            expect(statusChanges()).toEqual([
                {
                    tenant_id: TENANT_ID,
                    id: MANUAL_APPLICATION_ID,
                    user_id: CAROL_VOTER_ID,
                    area_id: STORY_IDS.secondArea,
                    election_event_id: EVENT_ID,
                },
            ])
        )
        await waitFor(() => expect(args.goBack).toHaveBeenCalledTimes(1))
    },
}

export const SearchTheRegistry: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        const registry = await voters(canvasElement)
        await registry.findByRole("radio", {name: /^Alice Example/})
        await userEvent.type(canvas.getByRole("textbox", {name: SEARCH}), "example")

        // The voters found by first name, last name or email, the closest first.
        const alicia = await registry.findByRole("radio", {
            name: /^Alicia Example.*Jun 18, 1991 · Lisbon.*1 of 4 details match$/,
        })
        await expect(
            canvas.getByText(
                "These are the voters in the registry that match your search. Choose the one " +
                    "this enrollment belongs to."
            )
        ).toBeVisible()
        expect(
            registry.getAllByRole("radio").map((radio) => radio.closest("label")?.textContent)
        ).toEqual([
            expect.stringMatching(/^AEAlice Example.*3 of 4 details match$/),
            expect.stringMatching(/^AEAlicia Example/),
            expect.stringMatching(/^RERobert Example.*Already enrolled · .+$/),
            expect.stringMatching(/^None of these is the voter/),
        ])
        // A voter who is already enrolled can't be chosen.
        await expect(registry.getByRole("radio", {name: /^Robert Example/})).toBeDisabled()
        expect(listFilters("user").slice(5)).toEqual(
            ["first_name", "last_name", "email"].map((column) => ({
                tenant_id: TENANT_ID,
                election_event_id: EVENT_ID,
                enabled: true,
                [column]: {IsLike: "example"},
            }))
        )

        await userEvent.click(alicia)
        await expect(
            await canvas.findByRole("heading", {
                name: "Compared with Alicia Example in the registry",
            })
        ).toBeVisible()
        await expect(
            canvas.getByRole("row", {name: "First Name Alice Alicia Different"})
        ).toBeVisible()
        await continueOn(canvasElement)
        await expect(
            canvas.getByRole("button", {
                name: /Find the voter.*Alicia Example · 1 of 4 details match/,
            })
        ).toBeVisible()
        await expect(
            (await decision(canvasElement)).getByText(
                /^Link this enrollment to Alicia Example in the registry\./
            )
        ).toBeVisible()
    },
}

/**
 * A Post-limited reviewer finds the voter in the elections of the enrollment's
 * Post their labels reach, the only lookup harvest answers them
 * (sequentech/meta#15728).
 */
export const PostLimitedFindsTheVoter: Story = {
    args: {userLabels: ["post-1"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        const registry = await voters(canvasElement)
        await registry.findByRole("radio", {name: /^Alice Example.*Best match/})
        await userEvent.type(canvas.getByRole("textbox", {name: SEARCH}), "alicia")
        await registry.findByRole("radio", {name: /^Alicia Example/})
        expect(listFilters("user")).toContainEqual(
            expect.objectContaining({first_name: {IsLike: "alicia"}})
        )
        for (const filter of listFilters("user")) {
            expect(filter).toMatchObject({
                enabled: true,
                election_id: STORY_IDS.election,
                authorized_to_election_alias: STORY_IDS.election,
            })
        }
    },
}

export const NobodyInTheRegistry: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        const registry = await voters(canvasElement)
        await registry.findByRole("radio", {name: /^Alice Example/})
        await userEvent.type(canvas.getByRole("textbox", {name: SEARCH}), "zzz")
        await expect(
            await canvas.findByText(
                "No voter in the registry matches. Try searching by name or email."
            )
        ).toBeVisible()
        expect(registry.getAllByRole("radio")).toHaveLength(1)
    },
}

export const RegistryFails: Story = {
    args: {registry: "error"},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        // Without the registry voter, the banner names the details that differ.
        await expect(
            canvas.getByText(
                "One detail doesn't match the registry: the date of birth. The approval rules " +
                    "ask a person to check this enrollment."
            )
        ).toBeVisible()
        await continueOn(canvasElement)
        await expect(await canvas.findByRole("alert")).toHaveTextContent(
            "The registry could not be searched."
        )
        expect((await voters(canvasElement)).getAllByRole("radio")).toHaveLength(1)
    },
}

export const RegistryLoading: Story = {
    args: {registry: "loading"},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        await expect(
            await canvas.findByRole("progressbar", {name: "Looking in the registry"})
        ).toBeVisible()
    },
}

export const TheVoterIsAlreadyEnrolled: Story = {
    args: {decides: "already-enrolled"},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        await userEvent.click(
            await (await voters(canvasElement)).findByRole("radio", {name: /^Alice Example/})
        )
        await continueOn(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Approve enrollment"}))
        const confirmation = await dialog("Approve Alice Example?")
        await userEvent.click(confirmation.getByRole("button", {name: "Approve"}))
        await notified("This voter is already enrolled.")
        // The review stays open.
        expect(args.goBack).not.toHaveBeenCalled()
        await waitFor(() =>
            expect(canvas.getByRole("button", {name: "Approve enrollment"})).toBeEnabled()
        )
    },
}

export const ApprovingFails: Story = {
    args: {decides: "error"},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Alice Example")
        await continueOn(canvasElement)
        await userEvent.click(
            await (await voters(canvasElement)).findByRole("radio", {name: /^Alice Example/})
        )
        await continueOn(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Approve enrollment"}))
        const confirmation = await dialog("Approve Alice Example?")
        await userEvent.click(confirmation.getByRole("button", {name: "Approve"}))
        await notified("The enrollment could not be approved")
        expect(args.goBack).not.toHaveBeenCalled()
    },
}

export const ApprovedEnrollment: Story = {
    args: {applicationId: SECOND_APPLICATION_ID},
    parameters: {
        expectedFailure: {
            reason:
                "Without the steps, whose titles are level 3 headings, the level 4 heading " +
                '"ID check" follows the applicant\'s name, a level 2 heading.',
            a11y: ["heading-order"],
        },
    },
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Bob Example")
        await expect(canvas.getByText("Approved")).toBeVisible()
        await expect(canvas.getByText("How this was decided")).toBeVisible()
        await expect(
            canvas.getByText("admin approved this enrollment on Jan 13, 2026.")
        ).toBeVisible()
        // The decision row and the record at enrollment both show what the rules decided.
        const decided = canvas.getAllByText("Rule 5 of matrix version 1 · Send to a person")
        expect(decided).toHaveLength(2)
        for (const line of decided) await expect(line).toBeVisible()
        await expect(
            within(canvas.getByRole("region", {name: /^At enrollment/})).getByRole("row", {
                name: "Rules decided Rule 5 of matrix version 1 · Send to a person",
            })
        ).toBeVisible()
        // A decided enrollment shows what the applicant wrote, without the steps.
        await expect(canvas.getByRole("row", {name: /Embassy Lisbon/})).toBeVisible()
        expect(canvas.queryByRole("list", {name: "Review steps"})).toBeNull()
        expect(canvas.queryByRole("button", {name: "Continue"})).toBeNull()
        expect(canvas.queryByRole("button", {name: "Approve enrollment"})).toBeNull()
        expect(canvas.queryByText(/Waiting/)).toBeNull()
        // The code the voter was given to quote to support.
        await expect(
            canvas.getByText(
                "bob@example.test · Reference 9WBC-1CCH · Applied Jan 12, 2026, 9:30 AM"
            )
        ).toBeVisible()
        await expect(canvas.getByRole("row", {name: "Support reference 9WBC-1CCH"})).toBeVisible()
        // The enrolled voter opens the Voters tab filtered to them.
        const voter = await canvas.findByRole("link", {name: "Robert Example (bob.example)"})
        expect(voter).toHaveAttribute(
            "href",
            `/sequent_backend_election_event/${EVENT_ID}?tabId=voters&voter=bob.example`
        )
        expect(listFilters("user")).toEqual([
            {tenant_id: TENANT_ID, election_event_id: EVENT_ID, user_ids: [BOB_VOTER_ID]},
        ])
        await userEvent.click(canvas.getByRole("button", {name: "Back to Approvals"}))
        expect(args.goBack).toHaveBeenCalledTimes(1)
    },
}

export const RejectedEnrollment: Story = {
    args: {applicationId: REJECTED_APPLICATION_ID},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await opened(canvasElement, "Dan Nobody")
        await expect(canvas.getByText("Rejected")).toBeVisible()
        await expect(canvas.getByText("How this was decided")).toBeVisible()
        await expect(
            canvas.getByText(
                "The approval rules rejected this enrollment automatically: no matching voter."
            )
        ).toBeVisible()
        await expectDecided(canvas, "Last rule of matrix version 1 · Reject")
        await userEvent.click(canvas.getByRole("button", {name: "See the rule"}))
        expect(args.onViewRule).toHaveBeenCalledWith(
            expect.objectContaining({
                id: REJECTED_APPLICATION_ID,
                annotations: expect.objectContaining({
                    decision: expect.objectContaining({matrix_version: 1, rule: null}),
                }),
            })
        )

        // A rejected enrollment can still be approved, once its voter is found.
        await continueOn(canvasElement)
        await expect(
            await canvas.findByText(
                "No voter in the registry matches. Try searching by name or email."
            )
        ).toBeVisible()
        await continueOn(canvasElement)
        const verdict = await decision(canvasElement)
        expect(verdict.getAllByRole("radio")).toHaveLength(1)
        await expect(verdict.getByRole("radio", {name: /^Approve/})).toBeDisabled()
        await expect(canvas.getByRole("button", {name: "Approve enrollment"})).toBeDisabled()
    },
}

export const Loading: Story = {
    args: {reads: "loading"},
    play: async ({canvasElement}) => {
        await waitFor(() => expect(reads("getOne", "sequent_backend_applications")).toHaveLength(1))
        await expect(
            within(canvasElement).getByRole("progressbar", {name: "Approvals"})
        ).toBeVisible()
    },
}

export const LoadFails: Story = {
    args: {reads: "error"},
    play: async ({canvasElement, args}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByRole("alert")).toHaveTextContent(
            "The enrollment could not be loaded."
        )
        await userEvent.click(canvas.getByRole("button", {name: "Back to Approvals"}))
        expect(args.goBack).toHaveBeenCalledTimes(1)
    },
}
