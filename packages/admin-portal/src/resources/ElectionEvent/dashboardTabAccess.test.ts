// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {showEventDashboardTab} from "./dashboardTabAccess"

const holding =
    (...held: IPermissions[]) =>
    (wanted: IPermissions | IPermissions[]) =>
        (Array.isArray(wanted) ? wanted : [wanted]).some((permission) => held.includes(permission))

describe("the event's Dashboard tab", () => {
    it("shows for a user with admin-dashboard-view and no labels", () => {
        expect(showEventDashboardTab(holding(IPermissions.ADMIN_DASHBOARD_VIEW), [])).toBe(true)
    })

    it("hides from a Post-limited user, even with admin-dashboard-view", () => {
        expect(
            showEventDashboardTab(holding(IPermissions.ADMIN_DASHBOARD_VIEW), ["post-a"])
        ).toBe(false)
    })

    it("hides without admin-dashboard-view", () => {
        expect(showEventDashboardTab(holding(), [])).toBe(false)
    })
})
