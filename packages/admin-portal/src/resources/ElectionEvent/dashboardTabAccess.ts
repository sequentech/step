// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"

/** Which dashboards of an event harvest lets the user read (/election-event/dashboard-scope). */
export enum EEventDashboardScope {
    /** The event's Dashboard, and that of each election they reach. */
    EVENT = "EVENT",
    /** Only the Dashboard of each election they reach. */
    ELECTION = "ELECTION",
}

export interface IEventDashboardScopeQuery {
    dashboardScope?: {scope: EEventDashboardScope} | null
}

type IsAuthorized = (permissions: IPermissions | IPermissions[]) => boolean

/**
 * Whether the Dashboard tab waits for harvest's scope: for a user with
 * permission labels, as their own list of elections is already filtered by
 * those labels and can't tell whether they reach every election.
 */
export const needsEventDashboardScope = (
    isAuthorized: IsAuthorized,
    permissionLabels: string[]
): boolean => permissionLabels.length > 0 && isAuthorized(IPermissions.ADMIN_DASHBOARD_VIEW)

/**
 * Whether an event shows its Dashboard tab. It needs admin-dashboard-view. A
 * user with permission labels (such as an inspector) sees it only when
 * harvest's `scope` says their labels reach every election of the event: the
 * event's counts are event-wide, and /election-event/stats refuses anyone
 * else. They see the Dashboard of their own election.
 */
export const showEventDashboardTab = (
    isAuthorized: IsAuthorized,
    permissionLabels: string[],
    scope: EEventDashboardScope | undefined
): boolean =>
    isAuthorized(IPermissions.ADMIN_DASHBOARD_VIEW) &&
    (permissionLabels.length === 0 || scope === EEventDashboardScope.EVENT)
