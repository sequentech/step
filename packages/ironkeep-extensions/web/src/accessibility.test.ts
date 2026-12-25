// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, beforeEach, expect, test} from "vitest"
import {userEvent} from "vitest/browser"
import type {AccessibilityData} from "./accessibility"
import "./accessibility"
import {COOKIE, ownersDomain, parseChoices, readChoices} from "./accessibility/settings"
import {applyPolicy, show} from "./testing"

const broken = applyPolicy()
afterEach(() => expect(broken).toEqual([]))

const texts: AccessibilityData["texts"] = {
    button: "Accessibility",
    title: "Settings",
    description: "How this site looks",
    textSize: {label: "Size", default: "Usual size", large: "Large", larger: "Larger"},
    contrast: {label: "Contrast", default: "Usual contrast", high: "High"},
    textSpacing: {label: "Spacing", default: "Usual spacing", wide: "Wide"},
    motion: {label: "Motion", default: "Usual motion", reduced: "Reduced"},
    reset: "Reset",
    close: "Close",
    applied: "{{setting}}: {{value}}",
    resetDone: "All as before",
}
const root = document.documentElement
const showSettings = () => {
    const shown = show("sequent-accessibility", {texts})
    const radio = (label: string) =>
        Array.from(shown.element.querySelectorAll("label")).find(
            (one) => one.textContent === label
        )!
    return {...shown, radio, dialog: shown.element.querySelector("dialog")!}
}

beforeEach(() => {
    document.cookie = `${COOKIE}=; Max-Age=0; Path=/`
})

test("changes the page at once, says so, and remembers it", async () => {
    const {button, dialog, element, radio} = showSettings()
    const usual = parseFloat(getComputedStyle(root).fontSize)
    await userEvent.click(button("Accessibility"))
    expect(dialog.open).toBe(true)
    await userEvent.click(radio("Larger"))
    await userEvent.click(radio("High"))
    expect(root.getAttribute("data-a11y-text-size")).toBe("larger")
    expect(root.getAttribute("data-a11y-contrast")).toBe("high")
    expect(parseFloat(getComputedStyle(root).fontSize)).toBe(usual * 1.5)
    expect(element.querySelector("[role=status]")?.textContent).toBe("Contrast: High")
    expect(readChoices()).toEqual({textSize: "larger", contrast: "high"})
    await userEvent.click(button("Close"))
    expect(dialog.open).toBe(false)

    // The next page
    element.remove()
    const next = showSettings()
    expect(next.radio("Larger").querySelector("input")?.checked).toBe(true)

    await userEvent.click(next.button("Accessibility"))
    await userEvent.click(next.button("Reset"))
    expect(root.hasAttribute("data-a11y-text-size")).toBe(false)
    expect(next.radio("Usual size").querySelector("input")?.checked).toBe(true)
    expect(readChoices()).toEqual({})
})

test("reads the cookie of the voting portal, and only what it knows", () => {
    const cookie = (value: unknown) =>
        `a=b; ${COOKIE}=${encodeURIComponent(JSON.stringify(value))}; c=d`
    expect(parseChoices(cookie({textSize: "large", motion: "reduced"}))).toEqual({
        textSize: "large",
        motion: "reduced",
    })
    expect(parseChoices(cookie({textSize: "huge", toString: "default", more: 1}))).toEqual({})
    for (const wrong of ["", `${COOKIE}=`, `${COOKIE}=%`, cookie(null), cookie([1])]) {
        expect(parseChoices(wrong)).toEqual({})
    }
})

test("finds the name that the cookie is for", () => {
    const nobodys = ["test", "co.test"]
    const of = (host: string) => ownersDomain(host, (name) => !nobodys.includes(name))
    expect(of("login.vote.owner.co.test")).toBe("owner.co.test")
    expect(of("login.owner.test")).toBe("owner.test")
    expect(of("localhost")).toBeUndefined()
    expect(of("127.0.0.1")).toBeUndefined()
    expect(of("[::1]")).toBeUndefined()
})
