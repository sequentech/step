// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {DatagridConfigurable, List, TextField, TextInput} from "react-admin"
import {AdminStoryProvider, type graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {resourceBoundary} from "@/__stories__/resourceBoundary"

/** A list of areas whose toolbar is `children`, for the buttons that act on the list. */
export const ToolbarList: React.FC<
    React.PropsWithChildren<{
        boundary: ReturnType<typeof graphqlBoundary>
        data: ReturnType<typeof resourceBoundary>
    }>
> = ({boundary, data, children}) => (
    <AdminStoryProvider boundary={boundary} dataProvider={data.provider}>
        <List
            resource="sequent_backend_area"
            filters={[<TextInput key="name" source="name@_ilike" label="Name" />]}
            disableSyncWithLocation
            actions={<>{children}</>}
        >
            <DatagridConfigurable bulkActionButtons={false} rowClick={false}>
                <TextField source="name" />
                <TextField source="description" />
            </DatagridConfigurable>
        </List>
    </AdminStoryProvider>
)

const noTooltip = () =>
    // The popper leaves after MUI's exit transition, which a loaded CI runner slows.
    waitFor(() => expect(within(document.body).queryByRole("tooltip")).toBeNull(), {timeout: 5000})

const shownTooltip = async () => {
    const tooltip = await within(document.body).findByRole("tooltip")
    await waitFor(() => expect(tooltip).toBeVisible())
    return tooltip
}

/** Hovers the button, reads its tooltip and leaves. Works on a disabled button too. */
export async function hoverTooltip(button: HTMLElement) {
    // The pointer reaches the wrapper of a disabled button, not the button.
    const item = button.closest<HTMLElement>(".toolbar-item")!
    await userEvent.hover(item)
    const {textContent} = await shownTooltip()
    await userEvent.unhover(item)
    await noTooltip()
    return textContent
}

/** Reaches the button with the Tab key, as the first one of the story, and reads its tooltip. */
export async function focusTooltip(button: HTMLElement) {
    await userEvent.tab()
    expect(button).toHaveFocus()
    return (await shownTooltip()).textContent
}
