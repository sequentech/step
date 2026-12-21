// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {EPublishType} from "./EPublishType"
import {canUsePublishAction, canWritePublication} from "./publicationWrite"

const holding =
    (...held: IPermissions[]) =>
    (permission: IPermissions) =>
        held.includes(permission)

describe("canWritePublication", () => {
    it("lets publish-write write every publication", () => {
        const holds = holding(IPermissions.PUBLISH_WRITE)
        expect(canWritePublication(holds, EPublishType.Event)).toBe(true)
        expect(canWritePublication(holds, EPublishType.Election)).toBe(true)
    })

    it("lets publish-election-write write an election's publication only", () => {
        const holds = holding(IPermissions.PUBLISH_ELECTION_WRITE)
        expect(canWritePublication(holds, EPublishType.Election)).toBe(true)
        expect(canWritePublication(holds, EPublishType.Event)).toBe(false)
        expect(canWritePublication(holds)).toBe(false)
    })

    it("writes nothing without either permission", () => {
        const holds = holding(IPermissions.PUBLISH_READ)
        expect(canWritePublication(holds, EPublishType.Election)).toBe(false)
        expect(canWritePublication(holds, EPublishType.Event)).toBe(false)
    })
})

describe("canUsePublishAction", () => {
    const actions = [
        IPermissions.PUBLISH_CREATE,
        IPermissions.PUBLISH_REGENERATE,
        IPermissions.PUBLISH_CHANGES,
    ]

    it("lets an election's own publisher create, regenerate and publish on its tab (meta#15537)", () => {
        // The COMELEC SBEI group: scoped write, none of the three UI permissions.
        const sbei = holding(IPermissions.PUBLISH_ELECTION_WRITE, IPermissions.PUBLISH_READ)
        for (const action of actions) {
            expect(canUsePublishAction(sbei, action, EPublishType.Election)).toBe(true)
        }
    })

    it("never extends an election's write to the whole event", () => {
        const sbei = holding(IPermissions.PUBLISH_ELECTION_WRITE, IPermissions.PUBLISH_READ)
        for (const action of actions) {
            expect(canUsePublishAction(sbei, action, EPublishType.Event)).toBe(false)
            expect(canUsePublishAction(sbei, action)).toBe(false)
        }
    })

    it("keeps each action's own permission working, and reading alone grants none", () => {
        for (const action of actions) {
            expect(canUsePublishAction(holding(action), action, EPublishType.Event)).toBe(true)
            expect(
                canUsePublishAction(
                    holding(IPermissions.PUBLISH_READ),
                    action,
                    EPublishType.Election
                )
            ).toBe(false)
        }
    })
})
