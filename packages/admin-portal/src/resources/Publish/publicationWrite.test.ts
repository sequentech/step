// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {EPublishType} from "./EPublishType"
import {canWritePublication} from "./publicationWrite"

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
