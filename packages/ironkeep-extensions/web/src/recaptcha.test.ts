// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {expect, test} from "vitest"
import type {RecaptchaCheck, RecaptchaData} from "./recaptcha"
import "./recaptcha"
import {show} from "./testing"

// Without the policy of the other elements: the page of this one allows scripts of a second server.

const scriptOf = (text: string) => URL.createObjectURL(new Blob([text], {type: "text/javascript"}))
const data = (script: string): RecaptchaData => ({
    script,
    siteKey: "key",
    action: "login",
    failed: "We could not check.",
    timeoutMs: 500,
})

test("says so if there is no answer, and asks again the next time", async () => {
    const {element} = show("sequent-recaptcha", data("/nowhere/api.js"))
    const check = element as RecaptchaCheck
    const said = () => element.querySelector('[role="alert"]')?.textContent
    expect(said()).toBe("")
    await expect(check.prepare()).rejects.toThrow()
    expect(said()).toBe("We could not check.")

    // It comes, but never gets anywhere.
    const slow = scriptOf(
        "window.grecaptcha = {ready: (then) => then(), execute: () => new Promise(() => {})}"
    )
    element.data = data(slow)
    expect(said()).toBe("")
    await expect(check.prepare()).rejects.toThrow("too long")
    expect(said()).toBe("We could not check.")

    const answers = "execute: async (key, {action}) => key + ':' + action + ':' + performance.now()"
    await import(
        /* @vite-ignore */ scriptOf(`window.grecaptcha = {ready: (then) => then(), ${answers}}`)
    )
    const first = await check.prepare()
    expect(said()).toBe("")
    expect(Object.keys(first)).toEqual(["g-recaptcha-response"])
    expect(first["g-recaptcha-response"]).toMatch(/^key:login:/)
    // Each answer counts once.
    expect(await check.prepare()).not.toEqual(first)
})
