// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Meta, StoryObj} from "@storybook/react-vite"

import {ConfirmationLayout} from "../ConfirmationLayout"
import {withCatalogue} from "./catalogue"

/**
 * What a voter sees once the ballot is in. The ballot ID is drawn the same way at
 * every width: its heading, the whole value, and the Copy and help buttons, which
 * move under the value on a phone.
 */
const meta: Meta<typeof ConfirmationLayout> = {
    title: "ballot/ConfirmationLayout",
    component: ConfirmationLayout,
    parameters: {backgrounds: {default: "white"}},
    decorators: [withCatalogue],
    args: {
        ballotId: "ABCD-EFGH",
        ballotIdCopyLabels: {
            copy: "Copy ballot ID",
            copied: "Ballot ID copied",
            error: "Could not copy ballot ID",
            short: {copy: "Copy", copied: "Copied"},
        },
        onTitleHelp: () => undefined,
        onBallotIdHelp: () => undefined,
        qrValue: "https://verify.example/ABCD-EFGH",
    },
}

export default meta

type Story = StoryObj<typeof ConfirmationLayout>

export const Primary: Story = {}

/** A full ballot hash wraps under its heading instead of being cut off. */
export const LongBallotId: Story = {
    args: {
        ballotId: "eee6fe54bc8a5f3fce2d2b8aa1909259ceaf7df3266302b7ce1a65ad85a53a92",
    },
}

/** On a phone, Copy and help take the line under the ballot ID. */
export const Narrow: Story = {
    globals: {viewport: {value: "iphone6", isRotated: false}},
}

/** In a demo the ballot ID is a button that explains the demo instead of a link. */
export const DemoBallotId: Story = {
    args: {onBallotIdClick: () => undefined},
}

/** The event hides auditing, so there is nothing to copy; help stays. */
export const WithoutCopy: Story = {
    args: {ballotIdCopyLabels: undefined},
}
