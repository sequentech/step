// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {ApprovalRecordedComparison} from "./ApprovalRecordedComparison"
import {EFieldMatch, EIdentityMethod, humanizeField} from "./approvalMatrix"
import type {IDecisionDetails} from "./approvalReview"

/** The comparison the rules recorded: a voter found whose date of birth differed. */
const FOUND: IDecisionDetails = {
    matrixVersion: 1,
    rule: null,
    conditions: {},
    identity: EIdentityMethod.VERIFIED,
    voterFound: true,
    alreadyEnrolled: false,
    approvedVoters: 0,
    fields: {
        firstName: EFieldMatch.MATCHES,
        lastName: EFieldMatch.MATCHES,
        dateOfBirth: EFieldMatch.DIFFERS,
    },
}

const meta = {
    title: "Admin/Approvals/ApprovalRecordedComparison",
    component: ApprovalRecordedComparison,
    args: {
        decision: FOUND,
        comparedFields: ["firstName", "lastName", "dateOfBirth", "embassy"],
        fieldLabel: humanizeField,
        decidedAt: "Jan 5, 2026, 10:00 AM",
        outcome: "Last rule of matrix version 1 · Send to a person",
    },
} satisfies Meta<typeof ApprovalRecordedComparison>
export default meta
type Story = StoryObj<typeof meta>

const row = (canvasElement: HTMLElement, name: string) =>
    within(canvasElement).getByRole("rowheader", {name}).closest("tr") as HTMLElement

export const VoterFound: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            canvas.getByRole("heading", {name: "At enrollment (Jan 5, 2026, 10:00 AM)"})
        ).toBeVisible()
        await expect(row(canvasElement, "Rules decided")).toHaveTextContent(
            "Last rule of matrix version 1 · Send to a person"
        )
        await expect(row(canvasElement, "Voter in the registry")).toHaveTextContent("Yes")
        await expect(row(canvasElement, "First Name")).toHaveTextContent("Same")
        // A detail that differed when the rules decided is highlighted.
        await expect(row(canvasElement, "Date Of Birth")).toHaveTextContent("Different")
        await expect(row(canvasElement, "Date Of Birth")).toHaveAttribute("data-same", "false")
        // A compared detail the record doesn't carry says so.
        await expect(row(canvasElement, "Embassy")).toHaveTextContent("Not recorded")
    },
}

export const MiddleNameOnItsOwnRow: Story = {
    args: {
        decision: {...FOUND, fields: {...FOUND.fields, middleName: EFieldMatch.DIFFERS}},
        comparedFields: ["firstName", "middleName", "lastName", "dateOfBirth"],
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(row(canvasElement, "First Name")).toHaveTextContent("Same")
        await expect(row(canvasElement, "Middle Name")).toHaveTextContent("Different")
        await expect(row(canvasElement, "Middle Name")).toHaveAttribute("data-same", "false")
        expect(canvas.queryByRole("rowheader", {name: /and Middle Name/})).toBeNull()
    },
}

export const MiddleNameNotRecorded: Story = {
    // Decided before the middle name had a result of its own.
    args: {comparedFields: ["firstName", "middleName", "lastName", "dateOfBirth"]},
    play: async ({canvasElement}) => {
        await expect(row(canvasElement, "First Name")).toHaveTextContent("Same")
        await expect(row(canvasElement, "Middle Name")).toHaveTextContent("Not recorded")
    },
}

export const NoVoterFound: Story = {
    args: {
        decision: {...FOUND, voterFound: false, fields: {}},
        outcome: "Last rule of matrix version 1 · Reject",
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(row(canvasElement, "Voter in the registry")).toHaveTextContent("No")
        await expect(row(canvasElement, "Already enrolled")).toHaveTextContent("No")
        // Without a voter there were no details to compare.
        await expect(canvas.queryByRole("rowheader", {name: "First Name"})).toBeNull()
    },
}
