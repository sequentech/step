// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Meta, StoryObj} from "@storybook/react-vite"
import BallotHash, {BallotHashCopyButton} from "../BallotHash"
import {INITIAL_VIEWPORTS} from "storybook/viewport"

const meta: Meta<typeof BallotHash> = {
    title: "components/BallotHash",
    component: BallotHash,
    parameters: {
        backgrounds: {
            default: "white",
        },
        viewport: {
            viewports: INITIAL_VIEWPORTS,
            defaultViewport: "iphone6",
        },
    },
}

export default meta

type Story = StoryObj<typeof BallotHash>

export const Primary: Story = {
    args: {
        hash: "eee6fe54bc8a5f3fce2d2b8aa1909259ceaf7df3266302b7ce1a65ad85a53a92",
    },
    parameters: {
        viewport: {
            disable: true,
        },
    },
}

/** The copy button as the confirmation screen draws it: the icon and a short label. */
export const LabelledCopyButton: StoryObj<typeof BallotHashCopyButton> = {
    render: (args) => <BallotHashCopyButton {...args} />,
    args: {
        hash: "eee6fe54bc8a5f3fce2d2b8aa1909259ceaf7df3266302b7ce1a65ad85a53a92",
        copyLabels: {
            copy: "Copy ballot ID",
            copied: "Ballot ID copied",
            error: "Could not copy ballot ID",
            short: {copy: "Copy", copied: "Copied"},
        },
    },
    parameters: {
        viewport: {
            disable: true,
        },
    },
}
