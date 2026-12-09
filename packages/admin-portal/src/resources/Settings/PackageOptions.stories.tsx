// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, within} from "storybook/test"
import {Stack} from "@mui/material"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {PackageOptions, RequirementsSummary} from "./PackageHub"
import {
    DEFAULT_IMPORT,
    DEFAULT_REQUIREMENTS,
    PACKAGE_SECTIONS,
    toggleImport,
    type ImportSelection,
    type PackageRequirements,
    type ProjectsChoice,
} from "./configurationPackage"

interface Scenario {
    disabled: boolean
    projectsPermitted: boolean
}

let boundary: ReturnType<typeof graphqlBoundary>

const Options: React.FC<Scenario> = ({disabled, projectsPermitted}) => {
    const [selection, setSelection] = useState<ImportSelection>(DEFAULT_IMPORT)
    const [requirements, setRequirements] = useState<PackageRequirements>(DEFAULT_REQUIREMENTS)
    const [projects, setProjects] = useState<ProjectsChoice>("import")
    return (
        <AdminStoryProvider boundary={boundary}>
            <Stack spacing={2} sx={{p: 2, maxWidth: 640}}>
                <span data-testid="story-requirements-summary">
                    <RequirementsSummary requirements={requirements} />
                </span>
                <PackageOptions
                    disabled={disabled}
                    selection={selection}
                    onToggleImport={(section) =>
                        setSelection((current) => toggleImport(current, section))
                    }
                    requirements={requirements}
                    onToggleRequirement={(section) =>
                        setRequirements({
                            ...requirements,
                            sections: requirements.sections.includes(section)
                                ? requirements.sections.filter((s) => s !== section)
                                : PACKAGE_SECTIONS.filter(
                                      (s) => s === section || requirements.sections.includes(s)
                                  ),
                        })
                    }
                    onCensus={(census) => setRequirements({...requirements, census})}
                    projects={projects}
                    projectsPermitted={projectsPermitted}
                    onToggleProjects={() =>
                        setProjects((current) => (current === "import" ? "skip" : "import"))
                    }
                />
            </Stack>
        </AdminStoryProvider>
    )
}

const meta = {
    title: "Admin/Settings/PackageOptions",
    component: PackageOptions,
    args: {disabled: false, projectsPermitted: true},
    beforeEach: async () => {
        boundary = graphqlBoundary({})
        await boundary.ready
    },
    render: (args) => <Options {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const panel = (canvasElement: HTMLElement) =>
    within(
        within(canvasElement).getByRole("group", {
            name: i18n.t("configurationPackage.options.title"),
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
        const projects = group.getByRole("checkbox", {name: "projects"})

        await expect(trustees).not.toBeChecked()
        await userEvent.click(trustees)
        await expect(trustees).toBeChecked()
        // Importing is not requiring: Trustees stays not required.
        await expect(group.getByRole("checkbox", {name: "trustees"})).not.toBeChecked()
        await expect(census).toBeChecked()
        await expect(census).toBeDisabled()
        await expect(projects).toBeChecked()

        await userEvent.click(event)
        await expect(census).not.toBeChecked()
        await expect(messaging).not.toBeChecked()
        await expect(messaging).toBeDisabled()
        await expect(projects).not.toBeChecked()
        await expect(projects).toBeDisabled()
        await expect(
            group.getByText(i18n.t("configurationPackage.importChoice.needsEvent"))
        ).toBeVisible()

        await userEvent.click(event)
        await expect(census).toBeChecked()
        await expect(messaging).toBeEnabled()
        await expect(projects).toBeChecked()
    },
}

export const RequiringSections: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const group = panel(canvasElement)
        // Messaging accounts is opt-in as a requirement; requiring it is one click.
        const messaging = group.getByRole("checkbox", {name: "messaging-accounts"})
        const summary = canvas.getByTestId("story-requirements-summary")
        const required = (selected: number) =>
            i18n.t("configurationPackage.workflow.optionsSummary", {
                selected,
                available: PACKAGE_SECTIONS.length,
            })
        // By default five sections are required (not Trustees, Message templates
        // or Messaging accounts).
        await expect(DEFAULT_REQUIREMENTS.sections).toHaveLength(5)
        await expect(summary).toHaveTextContent(required(5))
        await expect(messaging).not.toBeChecked()
        await userEvent.click(messaging)
        await expect(messaging).toBeChecked()
        await expect(summary).toHaveTextContent(required(6))
        // Projects is a choice only: it has no requirement box.
        await expect(
            within(group.getByTestId("package-option-projects")).getAllByRole("checkbox")
        ).toHaveLength(1)
        await expect(
            group.getByText(i18n.t("configurationPackage.options.neverRequired"))
        ).toBeVisible()
    },
}

export const HelpOnFocus: Story = {
    parameters: {widgets: ["InfoTip"]},
    play: async ({canvasElement}) => {
        const group = panel(canvasElement)
        const trustees = group.getByRole("checkbox", {name: "import trustees"})
        // Tab from the checkbox to its information button: the help shows.
        trustees.focus()
        await userEvent.tab()
        await expect(group.getByTestId("package-option-help-trustees")).toHaveFocus()
        await expect(
            await within(canvasElement.ownerDocument.body).findByRole("tooltip")
        ).toHaveTextContent(i18n.t("configurationPackage.importChoice.trusteesHelp"))
        // Activating it never toggles the checkbox.
        await userEvent.keyboard("{Enter}")
        await expect(trustees).not.toBeChecked()
    },
}

export const MissingProjectsPermission: Story = {
    args: {projectsPermitted: false},
    play: async ({canvasElement}) => {
        const group = panel(canvasElement)
        const projects = group.getByRole("checkbox", {name: "projects"})
        await expect(projects).toBeDisabled()
        await expect(projects).not.toBeChecked()
        await expect(
            group.getByText(i18n.t("configurationPackage.projects.notPermitted"))
        ).toBeVisible()
    },
}

export const LockedDuringApplication: Story = {
    args: {disabled: true},
    play: async ({canvasElement}) => {
        const group = panel(canvasElement)
        const event = group.getByRole("checkbox", {name: "import election-event"})
        await expect(event).toBeDisabled()
        await expect(event).toBeChecked()
        await expect(group.getByRole("checkbox", {name: "election-event"})).toBeDisabled()
    },
}
