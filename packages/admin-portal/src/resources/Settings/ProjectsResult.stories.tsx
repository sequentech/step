// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {ProjectsResult} from "./PackageHub"
import {readProjects} from "./configurationPackage"

interface Scenario {
    status: Record<string, unknown>
}

const counts = {create: 2, update: 0, unchanged: 0, delete: 0, kept: 1}
const name = "Synthetic overseas election"
const projectId = "6f1c1d9e-0000-4000-8000-00000000000a"
const unknownError = "The database did not confirm the import."
let boundary: ReturnType<typeof graphqlBoundary>

const meta = {
    title: "Admin/Settings/ProjectsResult",
    component: ProjectsResult,
    args: {
        status: {
            state: "previewed",
            preview: {projectId, name, projectExists: false, pluginEnabled: false, counts},
        },
    },
    beforeEach: async () => {
        boundary = graphqlBoundary({})
        await boundary.ready
    },
    render: ({status}) => {
        const projects = readProjects({choice: "import", status})
        if (!projects) throw new Error("Missing Projects receipt in story fixture")
        return (
            <AdminStoryProvider boundary={boundary}>
                <ProjectsResult projects={projects} />
            </AdminStoryProvider>
        )
    },
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const result = (canvasElement: HTMLElement) =>
    within(canvasElement).getByTestId("package-projects-result")

export const PreviewOfNewPlan: Story = {
    play: async ({canvasElement}) => {
        const receipt = result(canvasElement)
        await expect(receipt).toHaveAttribute("data-state", "previewed")
        await expect(
            within(receipt).getByText(i18n.t("configurationPackage.projects.newProject", {name}))
        ).toBeVisible()
        await expect(receipt).toHaveTextContent(i18n.t("configurationPackage.projects.willEnable"))
        await expect(within(receipt).getByTestId("package-projects-counts")).toHaveTextContent(
            i18n.t("configurationPackage.projects.counts", counts)
        )
    },
}

export const Applied: Story = {
    args: {status: {state: "applied", result: {projectId, enabledPlugin: true, counts}}},
    play: async ({canvasElement}) => {
        const receipt = result(canvasElement)
        await expect(receipt).toHaveAttribute("data-state", "applied")
        await expect(receipt).toHaveTextContent(i18n.t("configurationPackage.projects.enabled"))
    },
}

/** A write whose result is not known (an unknown preview wrote nothing: "not-previewed"). */
export const Unconfirmed: Story = {
    args: {status: {state: "unknown", step: "write", error: unknownError}},
    play: async ({canvasElement}) => {
        const receipt = result(canvasElement)
        await expect(receipt).toHaveAttribute("data-state", "unknown")
        await expect(receipt).toHaveTextContent(
            i18n.t("configurationPackage.projects.state.unknown")
        )
        await expect(receipt).toHaveTextContent(unknownError)
        await expect(
            within(receipt).queryByTestId("package-projects-counts")
        ).not.toBeInTheDocument()
    },
}
