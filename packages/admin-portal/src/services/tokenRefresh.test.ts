/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {forceTokenRefresh, parsePermissionLabels} from "./tokenRefresh"

const claims = (labels?: string) => ({
    "https://hasura.io/jwt/claims": {"x-hasura-permission-labels": labels},
})

describe("forceTokenRefresh", () => {
    beforeEach(() => localStorage.clear())

    it("refreshes regardless of expiry and returns the new token's labels", async () => {
        const keycloak: any = {token: "old", tokenParsed: claims(undefined)}
        keycloak.updateToken = jest.fn(async () => {
            keycloak.token = "new"
            keycloak.tokenParsed = claims('{"official","final-test","ert"}')
            keycloak.refreshTokenParsed = {exp: 4102444800}
            return true
        })
        await expect(forceTokenRefresh(keycloak)).resolves.toEqual([
            "official",
            "final-test",
            "ert",
        ])
        // A minValidity of -1 is the only value that never depends on expiry.
        expect(keycloak.updateToken).toHaveBeenCalledWith(-1)
        expect(localStorage.getItem("token")).toBe("new:4102444800")
    })

    it("propagates a failed refresh", async () => {
        const keycloak: any = {token: "old", updateToken: jest.fn(() => Promise.reject("x"))}
        await expect(forceTokenRefresh(keycloak)).rejects.toBe("x")
        expect(localStorage.getItem("token")).toBeNull()
    })
})

describe("parsePermissionLabels", () => {
    it("reads Hasura's array literal and tolerates a missing claim", () => {
        expect(parsePermissionLabels('{"a","b c"}')).toEqual(["a", "b c"])
        expect(parsePermissionLabels(undefined)).toEqual([])
        expect(parsePermissionLabels("{}")).toEqual([])
    })
})
