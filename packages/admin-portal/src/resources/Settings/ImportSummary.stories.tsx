// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {ImportSummary} from "./PackageHub"
import {DEFAULT_IMPORT, PACKAGE_SECTIONS, type ImportSelection} from "./configurationPackage"

interface Scenario {
    selection?: ImportSelection
}

let boundary: ReturnType<typeof graphqlBoundary>

const meta = {
    title: "Admin/Settings/ImportSummary",
    component: ImportSummary,
    beforeEach: async () => {
        boundary = graphqlBoundary({})
        await boundary.ready
    },
    render: ({selection}) => (
        <AdminStoryProvider boundary={boundary}>
            <div data-testid="story-import-summary">
                <ImportSummary selection={selection} />
            </div>
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const summary = (canvasElement: HTMLElement) =>
    within(canvasElement).getByTestId("story-import-summary")

const headline = (selected: number) =>
    i18n.t("configurationPackage.importChoice.summary", {
        selected,
        available: PACKAGE_SECTIONS.length,
    })

export const ExplicitSelection: Story = {
    args: {selection: DEFAULT_IMPORT},
    play: async ({canvasElement}) => {
        const result = summary(canvasElement)
        await expect(result).toHaveTextContent(headline(DEFAULT_IMPORT.length))
        await expect(result).toHaveTextContent(
            i18n.t("configurationPackage.importChoice.summarySkipped", {
                sections: i18n.t("configurationPackage.sections.trustees"),
            })
        )
    },
}

export const AllSelected: Story = {
    args: {selection: [...PACKAGE_SECTIONS]},
    play: async ({canvasElement}) => {
        await expect(summary(canvasElement)).toHaveTextContent(headline(PACKAGE_SECTIONS.length))
    },
}

export const EarlierReceiptWithoutSelection: Story = {
    play: async ({canvasElement}) => {
        await expect(summary(canvasElement)).toHaveTextContent(
            i18n.t("configurationPackage.importChoice.summaryAll")
        )
    },
}
