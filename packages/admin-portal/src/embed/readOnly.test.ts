/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The embed keeps the portal's screens read-only where a screen would let one edit: nothing
// is typed, pasted, dropped or cut into a field and no box is ticked; the rest still works.
import {installReadOnly} from "./readOnly"

let target: Document

beforeAll(() => {
    // Its own document, so the listeners stay out of other tests' way.
    target = document.implementation.createHTMLDocument("embed")
    installReadOnly(target)
})

const element = (tag: string, attributes: Record<string, string> = {}) => {
    const node = target.createElement(tag)
    for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value)
    target.body.appendChild(node)
    return node
}

/** Whether the default action of an event of `type` on `node` was cancelled. */
const refused = (node: EventTarget, type: string) => {
    const event = new Event(type, {bubbles: true, cancelable: true})
    node.dispatchEvent(event)
    return event.defaultPrevented
}

test.each(["beforeinput", "paste", "drop", "cut"])("refuses %s into a field", (type) => {
    expect(refused(element("input", {type: "text"}), type)).toBe(true)
    expect(refused(element("textarea"), type)).toBe(true)
})

test("refuses edits of editable content", () => {
    const editable = element("div", {contenteditable: "true"})
    // jsdom does not compute isContentEditable from the attribute.
    Object.defineProperty(editable, "isContentEditable", {value: true})
    expect(refused(editable, "beforeinput")).toBe(true)
})

test("leaves everything that is not a field alone", () => {
    expect(refused(element("div"), "paste")).toBe(false)
    expect(refused(element("button"), "cut")).toBe(false)
    expect(refused(target, "paste")).toBe(false)
})

test("refuses ticking a checkbox or a radio, but not other clicks", () => {
    const checkbox = element("input", {type: "checkbox"}) as HTMLInputElement
    checkbox.click()
    expect(checkbox.checked).toBe(false)
    const radio = element("input", {type: "radio", name: "choice"}) as HTMLInputElement
    radio.click()
    expect(radio.checked).toBe(false)
    expect(refused(element("input", {type: "text"}), "click")).toBe(false)
    // Navigation, tabs and menus are buttons and links: they still work.
    const button = element("button")
    const onClick = jest.fn()
    button.addEventListener("click", onClick)
    button.click()
    expect(onClick).toHaveBeenCalled()
    expect(refused(element("a", {href: "#tally"}), "click")).toBe(false)
})
