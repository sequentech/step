// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {UserProfileAttribute} from "@/gql/graphql"
import {
    ID_CARD_NUMBER_ATTR_NAME,
    ID_CARD_TYPE_ATTR_NAME,
    hasStoredValue,
    isRequiredOnVoterForm,
} from "./voterFieldRequirement"

const attribute = (name: string, roles?: string[]): UserProfileAttribute =>
    ({name, required: roles ? {roles} : null}) as UserProfileAttribute

describe("isRequiredOnVoterForm", () => {
    it.each([ID_CARD_NUMBER_ATTR_NAME, ID_CARD_TYPE_ATTR_NAME])(
        "does not demand %s from an existing voter that has none",
        (name) => {
            for (const storedValue of [undefined, [], [""], ["  "], ""]) {
                expect(
                    isRequiredOnVoterForm(attribute(name, ["user"]), {
                        createMode: false,
                        storedValue,
                    })
                ).toBe(false)
            }
        }
    )

    it.each([ID_CARD_NUMBER_ATTR_NAME, ID_CARD_TYPE_ATTR_NAME])(
        "keeps a stored %s from being cleared",
        (name) => {
            expect(
                isRequiredOnVoterForm(attribute(name, ["user"]), {
                    createMode: false,
                    storedValue: ["P1234567A"],
                })
            ).toBe(true)
        }
    )

    it.each([ID_CARD_NUMBER_ATTR_NAME, ID_CARD_TYPE_ATTR_NAME])(
        "still requires %s for a new voter",
        (name) => {
            expect(
                isRequiredOnVoterForm(attribute(name, ["user"]), {
                    createMode: true,
                    storedValue: undefined,
                })
            ).toBe(true)
        }
    )

    it("leaves other required attributes required on edit", () => {
        expect(
            isRequiredOnVoterForm(attribute("dateOfBirth", ["user"]), {
                createMode: false,
                storedValue: undefined,
            })
        ).toBe(true)
        expect(
            isRequiredOnVoterForm(attribute("username"), {
                createMode: false,
                storedValue: undefined,
            })
        ).toBe(true)
    })

    it("never requires an attribute the profile leaves optional", () => {
        expect(
            isRequiredOnVoterForm(attribute(ID_CARD_NUMBER_ATTR_NAME), {
                createMode: true,
                storedValue: undefined,
            })
        ).toBe(false)
        expect(
            isRequiredOnVoterForm(attribute("email", ["user"]), {
                createMode: true,
                storedValue: undefined,
            })
        ).toBe(false)
    })
})

describe("hasStoredValue", () => {
    it("counts only non-blank strings", () => {
        expect(hasStoredValue(["", "x"])).toBe(true)
        expect(hasStoredValue("x")).toBe(true)
        expect(hasStoredValue([" "])).toBe(false)
        expect(hasStoredValue(null)).toBe(false)
    })
})
