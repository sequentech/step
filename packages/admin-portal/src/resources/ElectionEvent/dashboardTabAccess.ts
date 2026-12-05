// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"

/**
 * Whether an event shows its Dashboard tab. It needs admin-dashboard-view,
 * and is hidden from Post-limited users (with permission labels, such as an
 * inspector): the event's counts are event-wide, and the server refuses them
 * (/election-event/stats). They see the Dashboard of their own election.
 */
export const showEventDashboardTab = (
    isAuthorized: (permissions: IPermissions | IPermissions[]) => boolean,
    permissionLabels: string[]
): boolean => permissionLabels.length === 0 && isAuthorized(IPermissions.ADMIN_DASHBOARD_VIEW)
