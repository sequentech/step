// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import en from "@/translations/en"
import {IPermissions} from "@/types/keycloak"
import {permissionQuickFilter} from "./permissionQuickFilter"

const englishLabel = (name: string): string =>
    (en.translations.usersAndRolesScreen.permissions as Record<string, string>)[name]

/** A role editor row: the canonical Keycloak name and its translated label. */
const row = (name: string | null | undefined, displayName?: string | null) => ({
    name,
    displayName,
})

const protectedActions = row(
    IPermissions.SIGN_CHANGE_SIGNING_RULES,
    englishLabel(IPermissions.SIGN_CHANGE_SIGNING_RULES)
)
const openVoting = row(IPermissions.SIGN_OPEN_VOTING, englishLabel(IPermissions.SIGN_OPEN_VOTING))
const signaturesTab = row(
    IPermissions.ELECTION_EVENT_SIGNATURES_TAB,
    englishLabel(IPermissions.ELECTION_EVENT_SIGNATURES_TAB)
)
const rows = [protectedActions, openVoting, signaturesTab]

/** The rows the grid keeps for a quick-filter term, as the data grid applies it. */
const matching = (term: unknown, candidates = rows) => {
    const applies = permissionQuickFilter(term)
    if (!applies) throw new Error(`no matcher for ${String(term)}`)
    return candidates.filter((candidate) => applies(candidate.displayName, candidate))
}

describe("permissionQuickFilter", () => {
    it("labels the fixture rows with their English translations", () => {
        // The label and the canonical name share no words, so the cases below
        // tell which of the two a match came from.
        expect(protectedActions.displayName).toBe("Sign: change the protected actions settings")
        expect(protectedActions.name).toBe("sign-change-signing-rules")
    })

    it("matches the raw canonical name regardless of case", () => {
        expect(matching("sign-change-signing-rules")).toEqual([protectedActions])
        expect(matching("SIGN-CHANGE-SIGNING-RULES")).toEqual([protectedActions])
        expect(matching("Signing-Rules")).toEqual([protectedActions])
    })

    it("matches the translated label regardless of case", () => {
        expect(matching("protected actions")).toEqual([protectedActions])
        expect(matching("pRoTeCtEd AcTiOnS")).toEqual([protectedActions])
        expect(matching("SIGN: OPEN VOTING")).toEqual([openVoting])
    })

    it("keeps every row a term matches by either name or label", () => {
        // "sign" is in every canonical name; "signatures" only in the tab's.
        expect(matching("sign")).toEqual(rows)
        expect(matching("signatures")).toEqual([signaturesTab])
    })

    it("trims the term before matching", () => {
        expect(matching("  Protected Actions\t")).toEqual([protectedActions])
    })

    it("rejects a row that matches neither the name nor the label", () => {
        expect(matching("tally")).toEqual([])
        // The same canonical name passes or fails on its label alone.
        const applies = permissionQuickFilter("rules")!
        expect(applies(undefined, row("sign-open-voting", "Rules of voting"))).toBe(true)
        expect(applies(undefined, row("sign-open-voting", "Sign: open voting"))).toBe(false)
    })

    it("falls back to the label when the canonical name is missing, and the reverse", () => {
        const applies = permissionQuickFilter("open voting")!
        expect(applies(undefined, row(undefined, "Sign: open voting"))).toBe(true)
        expect(applies(undefined, row(null, "Sign: open voting"))).toBe(true)
        expect(applies(undefined, row(undefined, "Sign: close voting"))).toBe(false)

        const byName = permissionQuickFilter("sign-open")!
        expect(byName(undefined, row("sign-open-voting", undefined))).toBe(true)
        expect(byName(undefined, row("sign-open-voting", null))).toBe(true)
        expect(byName(undefined, row(undefined, undefined))).toBe(false)
        expect(byName(undefined, row(null, null))).toBe(false)
    })

    it("matches the row, not the cell value the grid passes", () => {
        const applies = permissionQuickFilter("protected")!
        expect(applies("unrelated cell text", protectedActions)).toBe(true)
        expect(applies("protected", openVoting)).toBe(false)
    })

    it.each(["", "   ", "\n\t"])("applies no filter for the blank term %j", (term) => {
        expect(permissionQuickFilter(term)).toBeNull()
    })

    it.each([undefined, null, 42, ["sign"], {term: "sign"}])(
        "applies no filter for the non-text value %p",
        (value) => {
            expect(permissionQuickFilter(value)).toBeNull()
        }
    )
})
