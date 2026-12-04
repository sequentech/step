// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {ImportPicker} from "./PackageHub"
import {DEFAULT_IMPORT, toggleImport, type ImportSelection} from "./configurationPackage"

interface Scenario {
    disabled: boolean
}

let boundary: ReturnType<typeof graphqlBoundary>

const Picker: React.FC<Scenario> = ({disabled}) => {
    const [selection, setSelection] = useState<ImportSelection>(DEFAULT_IMPORT)
    return (
        <AdminStoryProvider boundary={boundary}>
            <ImportPicker
                disabled={disabled}
                selection={selection}
                onToggle={(section) => setSelection((current) => toggleImport(current, section))}
            />
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Settings/ImportPicker",
    component: ImportPicker,
    args: {disabled: false},
    beforeEach: async () => {
        boundary = graphqlBoundary({})
        await boundary.ready
    },
    render: (args) => <Picker {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const panel = (canvasElement: HTMLElement) =>
    within(
        within(canvasElement).getByRole("group", {
            name: i18n.t("configurationPackage.importChoice.title"),
        })
    )

export const ChoosingSections: Story = {
    play: async ({canvasElement}) => {
        const group = panel(canvasElement)
        const get = (name: string) => group.getByRole("checkbox", {name: `import ${name}`})
        const event = get("election-event")
        const messaging = get("messaging-accounts")
        const census = get("census")
        const trustees = get("trustees")

        await expect(trustees).not.toBeChecked()
        await userEvent.click(trustees)
        await expect(trustees).toBeChecked()
        await expect(event).toBeChecked()
        await expect(messaging).toBeChecked()
        await expect(census).toBeChecked()
        await expect(census).toBeDisabled()

        await userEvent.click(event)
        await expect(census).not.toBeChecked()
        await expect(census).toBeDisabled()
        await expect(messaging).not.toBeChecked()
        await expect(messaging).toBeDisabled()
        await expect(
            group.getByText(i18n.t("configurationPackage.importChoice.needsEvent"))
        ).toBeVisible()
        await expect(trustees).toBeChecked()

        await userEvent.click(event)
        await expect(census).toBeChecked()
        await expect(messaging).toBeEnabled()
        await expect(messaging).not.toBeChecked()
    },
}

export const LockedDuringApplication: Story = {
    args: {disabled: true},
    play: async ({canvasElement}) => {
        const group = panel(canvasElement)
        const event = group.getByRole("checkbox", {name: "import election-event"})
        await expect(event).toBeDisabled()
        await expect(event).toBeChecked()
    },
}
