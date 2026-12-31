// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {describe, expect, it, jest} from "@jest/globals"
import {normalizeLanguageCode, toBCP47} from "./i18n"

jest.mock("sequent-core", () => {
    const notLoaded = () => {
        throw new TypeError("Cannot read properties of undefined")
    }
    return {
        iso_639_2t_to_bcp47_js: notLoaded,
        locale_to_internal_language_code_js: notLoaded,
    }
})

describe("languages on a page that has not loaded the WASM module", () => {
    it.each([
        ["cat", "ca"],
        ["en", "en"],
        ["es", "es"],
        ["eu", "eu"],
        ["fr", "fr"],
        ["gl", "gl"],
        ["nl", "nl"],
        ["tl", "tl"],
    ])("tags the page's language %s as %s", (language, tag) => {
        expect(toBCP47(language)).toBe(tag)
    })

    it.each([
        ["ca-ES", "cat"],
        ["es-MX", "es"],
        ["en", "en"],
    ])("reads the locale %s as %s", (locale, language) => {
        expect(normalizeLanguageCode(locale)).toBe(language)
    })
})
