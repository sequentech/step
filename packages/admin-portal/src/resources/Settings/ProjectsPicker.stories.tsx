// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {ProjectsPicker} from "./PackageHub"
import type {ProjectsChoice} from "./configurationPackage"

interface Scenario {
    permitted: boolean
}

let boundary: ReturnType<typeof graphqlBoundary>

const Picker: React.FC<Scenario> = ({permitted}) => {
    const [choice, setChoice] = useState<ProjectsChoice>("import")
    return (
        <AdminStoryProvider boundary={boundary}>
            <ProjectsPicker
                permitted={permitted}
                choice={choice}
                onToggle={() => setChoice((current) => (current === "import" ? "skip" : "import"))}
            />
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Settings/ProjectsPicker",
    component: ProjectsPicker,
    args: {permitted: true},
    beforeEach: async () => {
        boundary = graphqlBoundary({})
        await boundary.ready
    },
    render: (args) => <Picker {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const group = (canvasElement: HTMLElement) =>
    within(
        within(canvasElement).getByRole("group", {
            name: i18n.t("configurationPackage.projects.title"),
        })
    )

export const OptOutAndBackIn: Story = {
    play: async ({canvasElement}) => {
        const panel = group(canvasElement)
        const checkbox = panel.getByRole("checkbox")
        await expect(checkbox).toBeEnabled()
        await expect(checkbox).toBeChecked()
        await userEvent.click(checkbox)
        await expect(checkbox).not.toBeChecked()
        await userEvent.click(checkbox)
        await expect(checkbox).toBeChecked()
        await expect(panel.getByText(i18n.t("configurationPackage.projects.help"))).toBeVisible()
    },
}

export const MissingPermission: Story = {
    args: {permitted: false},
    play: async ({canvasElement}) => {
        const panel = group(canvasElement)
        const checkbox = panel.getByRole("checkbox")
        await expect(checkbox).toBeDisabled()
        await expect(checkbox).not.toBeChecked()
        await expect(
            panel.getByText(i18n.t("configurationPackage.projects.notPermitted"))
        ).toBeVisible()
    },
}
