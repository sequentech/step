// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {getAuthenticatorAppCopy, type AuthenticatorAppCopy} from "./copy"

const LANGUAGES = ["en", "es", "tl", "ca", "eu", "gl", "fr", "nl"]

const texts = (copy: AuthenticatorAppCopy): string[] =>
    Object.values(copy).map((text: string | ((value: number) => string)) =>
        typeof text === "function" ? text(6) : text
    )

describe("getAuthenticatorAppCopy", () => {
    it("has the words in Tagalog", () => {
        const copy = getAuthenticatorAppCopy("tl")
        expect(copy.languageTag).toBe("tl")
        expect(copy.option).toBe("App na authenticator")
        expect(copy.optionHelp).toBe(
            "Padadalhan ka namin ng code sa email para kumpirmahin ang iyong address. Pagkatapos, ise-set up mo ang Google Authenticator o Microsoft Authenticator, na magbibigay sa iyo ng code tuwing magsa-sign in ka."
        )
        expect(copy.setupTitle).toBe("I-set up ang iyong app na authenticator")
        expect(copy.signInTitle).toBe("Ilagay ang code mula sa iyong app na authenticator")
        expect(copy.codeStep(6)).toBe("Ilagay ang 6-digit na code na ipinapakita ng app.")
        expect(copy.seconds(30)).toBe("30 segundo")
    })

    it("reads a regional tag as its language, and keeps the tag", () => {
        const copy = getAuthenticatorAppCopy("es-MX")
        expect(copy.languageTag).toBe("es-MX")
        expect(copy.option).toBe("App de autenticación")
    })

    it("falls back to English, and says so, for a language without the words", () => {
        const copy = getAuthenticatorAppCopy("de")
        expect(copy.languageTag).toBe("en")
        expect(copy.option).toBe("Authenticator app")
    })

    it("has every text in every language, in plain punctuation", () => {
        const english = texts(getAuthenticatorAppCopy("en"))
        for (const language of LANGUAGES) {
            const copy = getAuthenticatorAppCopy(language)
            expect(copy.languageTag).toBe(language)
            const translated = texts(copy)
            expect(translated).toHaveLength(english.length)
            for (const text of translated) {
                expect(text.trim()).not.toBe("")
                expect(text).not.toMatch(/[—–]/)
            }
            expect(copy.codeStep(8)).toContain("8")
            expect(copy.seconds(60)).toContain("60")
        }
    })
})
