// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {EEventPublishTab, eventPublishTab} from "./publishTabAccess"

const granted =
    (...held: IPermissions[]) =>
    (permissions: IPermissions | IPermissions[]) =>
        (Array.isArray(permissions) ? permissions : [permissions]).some((p) => held.includes(p))

const open = {locked: false, archived: false}

describe("eventPublishTab (meta#15804)", () => {
    it("is the ordinary Publish tab with the Publish tab permission", () => {
        expect(eventPublishTab(granted(IPermissions.ELECTION_EVENT_PUBLISH_TAB), open)).toBe(
            EEventPublishTab.PUBLISH
        )
        expect(
            eventPublishTab(
                granted(
                    IPermissions.ELECTION_EVENT_PUBLISH_TAB,
                    IPermissions.SCHEDULED_EVENT_WRITE
                ),
                open
            )
        ).toBe(EEventPublishTab.PUBLISH)
    })

    it("keeps Lock down now, alone, for a scheduler without the Publish tab", () => {
        expect(eventPublishTab(granted(IPermissions.SCHEDULED_EVENT_WRITE), open)).toBe(
            EEventPublishTab.LOCKDOWN_ONLY
        )
    })

    it("has no tab for a user who may neither publish nor schedule", () => {
        expect(eventPublishTab(granted(), open)).toBe(EEventPublishTab.NONE)
        expect(eventPublishTab(granted(IPermissions.PUBLISH_READ), open)).toBe(
            EEventPublishTab.NONE
        )
    })

    it("has no tab while locked down: the banner offers ending it", () => {
        const all = granted(
            IPermissions.ELECTION_EVENT_PUBLISH_TAB,
            IPermissions.SCHEDULED_EVENT_WRITE
        )
        expect(eventPublishTab(all, {locked: true, archived: false})).toBe(EEventPublishTab.NONE)
        expect(
            eventPublishTab(granted(IPermissions.SCHEDULED_EVENT_WRITE), {
                locked: true,
                archived: false,
            })
        ).toBe(EEventPublishTab.NONE)
    })

    it("gives an archived event no lockdown-only tab", () => {
        const archived = {locked: false, archived: true}
        expect(eventPublishTab(granted(IPermissions.SCHEDULED_EVENT_WRITE), archived)).toBe(
            EEventPublishTab.NONE
        )
        // Publish is unchanged; the button hides itself on an archived event.
        expect(eventPublishTab(granted(IPermissions.ELECTION_EVENT_PUBLISH_TAB), archived)).toBe(
            EEventPublishTab.PUBLISH
        )
    })
})
