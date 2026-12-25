// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, expect, onTestFinished, test} from "vitest"
import {userEvent} from "vitest/browser"
import "./language"
import {ofPortal} from "./language"
import {applyPolicy, show} from "./testing"

const broken = applyPolicy()
afterEach(() => expect(broken).toEqual([]))

const COOKIE = "TEST_LANGUAGE"

/** A link that stays where it is, with something in it as in the list of languages. */
function linkTo(href: string) {
    const link = document.createElement("a")
    const inner = document.createElement("span")
    inner.textContent = "Go"
    link.href = href
    link.append(inner)
    link.addEventListener("click", (event) => event.preventDefault())
    document.body.append(link)
    onTestFinished(() => link.remove())
    return inner
}

test("tells the portals about a language when somebody chooses it", async () => {
    show("sequent-language", {cookie: COOKIE})
    await userEvent.click(linkTo("/realms/r/login-actions/authenticate?login=x"))
    expect(document.cookie).not.toContain(COOKIE)
    await userEvent.click(linkTo("/realms/r/login-actions/authenticate?login=x&kc_locale=ca-ES"))
    expect(document.cookie).toContain(`${COOKIE}=cat`)
    await userEvent.click(linkTo("?kc_locale=es"))
    expect(document.cookie).toContain(`${COOKIE}=es`)
    document.cookie = `${COOKIE}=; Max-Age=0; Path=/`
})

test("tells them at once where the realm decides about it", () => {
    show("sequent-language", {cookie: COOKIE, language: "ca"})
    expect(document.cookie).toContain(`${COOKIE}=cat`)
    document.cookie = `${COOKIE}=; Max-Age=0; Path=/`
})

test("knows the names of the portals", () => {
    expect(["en-GB", "CA", "tl", "x;y", ""].map(ofPortal)).toEqual(["en", "cat", "tl", undefined, undefined])
})
