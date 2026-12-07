// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {getCleanHref, OIDC_RESPONSE_PARAMS} from "./cleanHref"

const LOGIN_URL = "https://voting.example.test/tenant/tenant-id/event/event-id/login"

describe("getCleanHref", () => {
    it.each(OIDC_RESPONSE_PARAMS)("strips %s from the query", (name) => {
        expect(getCleanHref(`${LOGIN_URL}?${name}=leftover`)).toBe(LOGIN_URL)
    })

    it("strips every OIDC response parameter at once", () => {
        expect(
            getCleanHref(
                `${LOGIN_URL}?code=c&state=s&session_state=ss&iss=https%3A%2F%2Fkc.example.test` +
                    "&error=access_denied&error_description=Denied+by+user&error_uri=https%3A%2F%2Fe"
            )
        ).toBe(LOGIN_URL)
    })

    it("keeps the path, the other query parameters and the hash as they were", () => {
        expect(getCleanHref(`${LOGIN_URL}?lang=tl&code=c&q=a%20b+c&kiosk&state=s#section-2`)).toBe(
            `${LOGIN_URL}?lang=tl&q=a%20b+c&kiosk#section-2`
        )
    })

    it("strips a parameter whose name is percent-encoded", () => {
        expect(getCleanHref(`${LOGIN_URL}?lang=tl&%63ode=c`)).toBe(`${LOGIN_URL}?lang=tl`)
    })

    it("keeps parameters that only look like OIDC response parameters", () => {
        const href = `${LOGIN_URL}?codes=1&error_code=2&mystate=3&iss_hint=4`
        expect(getCleanHref(href)).toBe(href)
    })

    it("leaves the hash alone, which the adapter reads itself", () => {
        const href = `${LOGIN_URL}?lang=tl#state=s&code=c`
        expect(getCleanHref(href)).toBe(href)
    })

    it.each([
        LOGIN_URL,
        `${LOGIN_URL}?lang=tl&kiosk`,
        `${LOGIN_URL}?lang=tl&&kiosk#top`,
        `${LOGIN_URL}#top`,
    ])("leaves the clean URL %s unchanged", (href) => {
        expect(getCleanHref(href)).toBe(href)
    })

    it("returns a value it cannot parse unchanged", () => {
        expect(getCleanHref("not a url?code=c")).toBe("not a url?code=c")
    })

    it("reads the current location by default", () => {
        window.history.replaceState(null, "", "/tenant/t/event/e/vote?code=c&lang=tl#top")
        expect(getCleanHref()).toBe("http://localhost/tenant/t/event/e/vote?lang=tl#top")
    })
})
