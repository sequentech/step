/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {describe, expect, it} from "@jest/globals"
import {
    cleanAddressBarBeforeInit,
    getCleanHref,
    getCleanHrefBeforeInit,
    OIDC_RESPONSE_PARAMS,
} from "./cleanHref"

const LOGIN_URL = "https://voting.example.test/tenant/tenant-id/event/event-id/login"

describe("getCleanHref", () => {
    it.each(OIDC_RESPONSE_PARAMS)("strips %s from the query", (name) => {
        expect(getCleanHref(`${LOGIN_URL}?${name}=leftover`)).toBe(LOGIN_URL)
    })

    it.each(OIDC_RESPONSE_PARAMS)("strips %s from the hash", (name) => {
        expect(getCleanHref(`${LOGIN_URL}#${name}=leftover`)).toBe(LOGIN_URL)
    })

    it("strips every OIDC response parameter at once", () => {
        expect(
            getCleanHref(
                `${LOGIN_URL}?code=c&state=s&session_state=ss&iss=https%3A%2F%2Fkc.example.test` +
                    "&error=access_denied&error_description=Denied+by+user&error_uri=https%3A%2F%2Fe" +
                    "#state=s&session_state=ss&iss=i&code=c"
            )
        ).toBe(LOGIN_URL)
    })

    it("keeps the path, the other query parameters and the hash as they were", () => {
        expect(getCleanHref(`${LOGIN_URL}?lang=tl&code=c&q=a%20b+c&kiosk&state=s#section-2`)).toBe(
            `${LOGIN_URL}?lang=tl&q=a%20b+c&kiosk#section-2`
        )
    })

    it("keeps a route in the hash", () => {
        expect(getCleanHref(`${LOGIN_URL}#/route&code=c&tab=2`)).toBe(`${LOGIN_URL}#/route&tab=2`)
        // Keycloak reads this hash as one parameter named "/route?code", and accepts it.
        expect(getCleanHref(`${LOGIN_URL}#/route?code=c`)).toBe(`${LOGIN_URL}#/route?code=c`)
    })

    it("strips a parameter whose name is percent-encoded or has no value", () => {
        expect(getCleanHref(`${LOGIN_URL}?lang=tl&%63ode=c&state#iss`)).toBe(`${LOGIN_URL}?lang=tl`)
    })

    it("keeps parameters that only look like OIDC response parameters", () => {
        const href = `${LOGIN_URL}?codes=1&error_code=2&mystate=3&iss_hint=4#statement=5`
        expect(getCleanHref(href)).toBe(href)
    })

    it("strips a callback from the hash too, since it is never part of a redirect URI", () => {
        expect(getCleanHref(`${LOGIN_URL}?lang=tl#state=s&code=c`)).toBe(`${LOGIN_URL}?lang=tl`)
    })

    it.each([
        LOGIN_URL,
        `${LOGIN_URL}?lang=tl&kiosk`,
        `${LOGIN_URL}?lang=tl&&kiosk#top`,
        `${LOGIN_URL}#top`,
        `${LOGIN_URL}#/route?tab=2`,
    ])("leaves the clean URL %s unchanged", (href) => {
        expect(getCleanHref(href)).toBe(href)
    })

    it("returns a value it cannot parse unchanged", () => {
        expect(getCleanHref("not a url?code=c")).toBe("not a url?code=c")
    })

    it("reads the current location by default", () => {
        window.history.replaceState(null, "", "/tenant/t/event/e/vote?code=c&lang=tl#iss=i&top")
        expect(getCleanHref()).toBe("http://localhost/tenant/t/event/e/vote?lang=tl#top")
    })
})

describe("getCleanHrefBeforeInit", () => {
    it("keeps a hash keycloak-js reads as its callback", () => {
        expect(
            getCleanHrefBeforeInit(`${LOGIN_URL}?code=old#state=s&session_state=ss&iss=i&code=c`)
        ).toBe(`${LOGIN_URL}#state=s&session_state=ss&iss=i&code=c`)
        expect(getCleanHrefBeforeInit(`${LOGIN_URL}#error=login_required&state=s`)).toBe(
            `${LOGIN_URL}#error=login_required&state=s`
        )
    })

    it("strips leftovers from a hash that is not a callback", () => {
        expect(getCleanHrefBeforeInit(`${LOGIN_URL}#session_state=ss&iss=i`)).toBe(LOGIN_URL)
        expect(getCleanHrefBeforeInit(`${LOGIN_URL}#/route&code=c`)).toBe(`${LOGIN_URL}#/route`)
        expect(getCleanHrefBeforeInit(`${LOGIN_URL}#state=s&code=`)).toBe(LOGIN_URL)
    })

    it("strips the query and leaves a clean URL unchanged", () => {
        expect(getCleanHrefBeforeInit(`${LOGIN_URL}?lang=tl&error=e#top`)).toBe(
            `${LOGIN_URL}?lang=tl#top`
        )
        expect(getCleanHrefBeforeInit(`${LOGIN_URL}?lang=tl#top`)).toBe(`${LOGIN_URL}?lang=tl#top`)
    })

    it("reads the current location by default", () => {
        window.history.replaceState(null, "", "/tenant/t/event/e/vote?state=s#state=s&code=c")
        expect(getCleanHrefBeforeInit()).toBe(
            "http://localhost/tenant/t/event/e/vote#state=s&code=c"
        )
    })
})

describe("cleanAddressBarBeforeInit", () => {
    it("removes the leftovers from the address bar and keeps the history state", () => {
        window.history.replaceState({idx: 3}, "", "/tenant/t/event/e/vote?lang=tl&code=c#iss=i")
        cleanAddressBarBeforeInit()
        expect(window.location.href).toBe("http://localhost/tenant/t/event/e/vote?lang=tl")
        expect(window.history.state).toEqual({idx: 3})
    })

    it("leaves a callback in the hash for keycloak-js", () => {
        window.history.replaceState(null, "", "/tenant/t/event/e/vote#state=s&code=c")
        cleanAddressBarBeforeInit()
        expect(window.location.href).toBe("http://localhost/tenant/t/event/e/vote#state=s&code=c")
    })
})
