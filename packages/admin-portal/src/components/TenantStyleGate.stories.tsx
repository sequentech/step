// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useState} from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, waitFor, within} from "storybook/test"
import {Typography} from "@mui/material"
import {testDataProvider, type DataProvider} from "react-admin"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, TENANT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {TenantStyleGate} from "./TenantStyleGate"

interface Scenario {
    /** Whether the tenant read answers; when it doesn't, its look never applies. */
    tenantAnswers: boolean
}

/** A tenant without custom CSS, so its look applies as soon as it is read. */
const tenantReader = (answers: boolean): DataProvider => {
    const getOne = () =>
        answers ? Promise.resolve({data: {id: TENANT_ID, annotations: {}}}) : new Promise(() => {})
    return testDataProvider({getOne: getOne as DataProvider["getOne"]})
}

function Fixture({tenantAnswers}: Scenario) {
    const [boundary] = useState(() => graphqlBoundary({}))
    const [dataProvider] = useState(() => tenantReader(tenantAnswers))
    return (
        <AdminStoryProvider boundary={boundary} dataProvider={dataProvider}>
            <TenantStyleGate>
                <Typography variant="h4" component="h1">
                    Election events
                </Typography>
            </TenantStyleGate>
        </AdminStoryProvider>
    )
}

/**
 * The gate's own loader: the status region with its label. The story
 * harness has other status regions, such as the current location.
 */
function tenantLoader(canvas: ReturnType<typeof within>) {
    const label = i18n.t("loadingTenantLook")
    const regions: HTMLElement[] = canvas.queryAllByRole("status")
    return regions.find((region) => within(region).queryByText(label) !== null)
}

const meta = {
    title: "Admin/Components/TenantStyleGate",
    component: TenantStyleGate,
    args: {tenantAnswers: true},
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

/** The app shows once the tenant is read and its look applies. */
export const ShowsOnceTheLookApplies: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByRole("heading", {name: "Election events"})).toBeVisible()
        expect(tenantLoader(canvas)).toBeUndefined()
    },
}

/** While the tenant's look loads, a neutral loader stands in for the app. */
export const WaitsForTheTenantLook: Story = {
    args: {tenantAnswers: false},
    parameters: {widgets: ["TenantStyleLoader"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await waitFor(() => expect(tenantLoader(canvas)).toBeVisible())
        expect(canvas.queryByRole("heading", {name: "Election events"})).toBeNull()
    },
}
