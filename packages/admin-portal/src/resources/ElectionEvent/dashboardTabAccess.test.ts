// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {
    EEventDashboardScope,
    needsEventDashboardScope,
    showEventDashboardTab,
} from "./dashboardTabAccess"

const holding =
    (...held: IPermissions[]) =>
    (wanted: IPermissions | IPermissions[]) =>
        (Array.isArray(wanted) ? wanted : [wanted]).some((permission) => held.includes(permission))

const POSTS = ["BANGKOK", "HONGKONG", "CANBERRA", "MELBOURNE"]
const viewer = holding(IPermissions.ADMIN_DASHBOARD_VIEW)

describe("the event's Dashboard tab", () => {
    it("shows for a user with admin-dashboard-view and no labels, without asking the server", () => {
        expect(needsEventDashboardScope(viewer, [])).toBe(false)
        expect(showEventDashboardTab(viewer, [], undefined)).toBe(true)
    })

    it("shows for a user whose labels the server says reach every Post", () => {
        expect(needsEventDashboardScope(viewer, POSTS)).toBe(true)
        expect(showEventDashboardTab(viewer, POSTS, EEventDashboardScope.EVENT)).toBe(true)
    })

    it("hides from a user the server limits to some Posts: 1 label, or 3 of 4", () => {
        for (const labels of [POSTS.slice(0, 1), POSTS.slice(0, 3)]) {
            expect(needsEventDashboardScope(viewer, labels)).toBe(true)
            expect(showEventDashboardTab(viewer, labels, EEventDashboardScope.ELECTION)).toBe(false)
        }
    })

    it("hides from a user with labels until the server answers, or when it fails", () => {
        expect(showEventDashboardTab(viewer, POSTS, undefined)).toBe(false)
    })

    it("hides without admin-dashboard-view, whatever the labels", () => {
        expect(needsEventDashboardScope(holding(), POSTS)).toBe(false)
        expect(showEventDashboardTab(holding(), [], undefined)).toBe(false)
        expect(showEventDashboardTab(holding(), POSTS, EEventDashboardScope.EVENT)).toBe(false)
    })
})
