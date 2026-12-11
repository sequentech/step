// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {electionAuthorizationAlias} from "./electionAuthorizationAlias"

describe("electionAuthorizationAlias", () => {
    it("uses the external_id when it is set", () => {
        expect(
            electionAuthorizationAlias({
                id: "election",
                external_id: " center:1:context:POST:test ",
            })
        ).toBe("center:1:context:POST:test")
    })

    it.each([null, undefined, "", "   "])("falls back to the id for external_id %p", (value) => {
        expect(electionAuthorizationAlias({id: "election", external_id: value})).toBe("election")
    })

    it("is undefined without an election", () => {
        expect(electionAuthorizationAlias(undefined)).toBeUndefined()
    })
})
