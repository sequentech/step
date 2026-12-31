// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useTreeMenuData} from "../use-tree-menu-hook"

/** The side menu's watch of the event tree, for stories of components that refetch it. */
export function SidebarTree({isArchivedTab = false}: {isArchivedTab?: boolean}) {
    useTreeMenuData(isArchivedTab)
    return null
}
