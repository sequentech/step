/**
 * @jest-environment jsdom
 * @jest-environment-options {"url": "https://voting.portal.co.uk/"}
 */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {getValueFromCookie, setCookie} from "./cookies"

const COOKIE = "LANGUAGE"

afterEach(() => jest.restoreAllMocks())

describe("setCookie", () => {
    it("lets the other hosts of the site read the cookie", () => {
        const write = jest.spyOn(document, "cookie", "set")

        setCookie(COOKIE, "es")

        expect(write).toHaveBeenLastCalledWith(
            `${COOKIE}=es; Path=/; SameSite=Lax; Domain=portal.co.uk; Secure`
        )
        expect(getValueFromCookie(COOKIE)).toBe("es")
    })

    it("replaces the previous value and leaves no other cookie", () => {
        setCookie(COOKIE, "es")
        setCookie(COOKIE, "ca")

        expect(document.cookie).toBe(`${COOKIE}=ca`)
    })
})
