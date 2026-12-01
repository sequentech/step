// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ELECTIONS_SOURCE, attributeSource, omittedColumns} from "./voterDefaultColumns"

const BASE = ["id", "email_verified", "email", "messaging_channel"]
const ATTRIBUTES = [
    "middleName",
    "dateOfBirth",
    "termsOfService",
    "sequent.read-only.verified-channels",
    "embassy",
]

describe("the Voters tab's default columns", () => {
    it("shows middle name and date of birth, and hides the voter-specific columns", () => {
        const omit = omittedColumns(BASE, ATTRIBUTES, true)
        expect(omit).not.toContain(attributeSource("middleName"))
        expect(omit).not.toContain(attributeSource("dateOfBirth"))
        for (const hidden of [
            "username",
            ELECTIONS_SOURCE,
            attributeSource("annotations"),
            attributeSource("termsOfService"),
            attributeSource("sequent.read-only.verified-channels"),
        ]) {
            expect(omit).toContain(hidden)
        }
    })

    it("keeps hiding the table's base columns and every other attribute", () => {
        const omit = omittedColumns(BASE, ATTRIBUTES, true)
        expect(omit).toEqual(expect.arrayContaining([...BASE, attributeSource("embassy")]))
        expect(new Set(omit).size).toBe(omit.length)
    })

    it("leaves Users and Roles as it was", () => {
        expect(omittedColumns(BASE, ATTRIBUTES, false)).toEqual([
            ...BASE,
            ...ATTRIBUTES.map(attributeSource),
        ])
    })
})
