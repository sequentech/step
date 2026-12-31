// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, beforeEach, describe, expect, test, vi} from "vitest"
import {userEvent} from "vitest/browser"
import {cleanCode, secondsUntil, type OtpInputData} from "./otp-input"
import {applyPolicy, show} from "./testing"

const broken = applyPolicy()
afterEach(() => expect(broken).toEqual([]))

const code = {label: "Code", submit: "Go on"}
const resend = {label: "Send again", wait: "Again in {0} seconds", seconds: 60, left: 60}
const showInput = (data: OtpInputData) => {
    const shown = show("sequent-otp-input", data)
    const input = shown.element.querySelector("input")!
    const boxes = () =>
        Array.from(shown.element.querySelectorAll(".sequent-otp-box"), (box) => box.textContent)
    return {...shown, input, boxes}
}

test("keeps what belongs to a code", () => {
    expect(cleanCode(" 12-34 567", 6)).toBe("123456")
    expect(cleanCode("ab-1 2c", 6)).toBe("12")
    expect(cleanCode("ab-1 2c", 6, true)).toBe("AB12C")
})

test("counts whole seconds", () => {
    expect([5000, 4001, 1, 0, -1].map((end) => secondsUntil(end, 0))).toEqual([5, 5, 1, 0, 0])
})

describe("the code", () => {
    test("is one field with a label, for the code of a message", () => {
        const {input, boxes} = showInput({code})
        expect(input.labels?.[0]?.textContent).toBe("Code")
        expect(input.autocomplete).toBe("one-time-code")
        expect(input.inputMode).toBe("numeric")
        expect(document.activeElement).toBe(input)
        expect(boxes()).toHaveLength(6)
    })

    test("shows in the boxes and is sent under its name", async () => {
        const {answers, boxes, button} = showInput({code: {...code, name: "pin", length: 4}})
        await userEvent.keyboard("12x3")
        expect(boxes()).toEqual(["1", "2", "3", ""])
        await userEvent.keyboard("4")
        expect(boxes()).toEqual(["1", "2", "3", "4"])
        // Nothing is sent by itself: people see what they have typed first.
        expect(answers).toEqual([])
        expect(document.activeElement).toBe(button("Go on"))
        await userEvent.keyboard("{Enter}")
        expect(answers).toEqual([{pin: "1234"}])
    })

    test("may be pasted with whatever stands around it", async () => {
        const {input, boxes} = showInput({code})
        input.value = "Your code: 123 456."
        input.dispatchEvent(new InputEvent("input", {inputType: "insertFromPaste"}))
        expect(boxes().join("")).toBe("123456")
    })

    test("is not sent before it is whole", async () => {
        const {answers, button} = showInput({code})
        await userEvent.keyboard("123{Enter}")
        await userEvent.click(button("Go on"))
        expect(answers).toEqual([])
    })

    test("can be corrected in the middle", async () => {
        const {input, boxes} = showInput({code})
        await userEvent.keyboard("12345")
        input.setSelectionRange(1, 2)
        await userEvent.keyboard("9")
        expect(boxes().join("")).toBe("19345")
        expect(input.selectionStart).toBe(2)
    })

    test("says what was wrong with the last one", () => {
        const {input, element} = showInput({code: {...code, error: "Wrong code"}})
        expect(input.getAttribute("aria-invalid")).toBe("true")
        const described = element.querySelector(`#${input.getAttribute("aria-describedby")}`)
        expect(described?.textContent).toBe("Wrong code")
    })
})

describe("sending again", () => {
    beforeEach(() => {
        vi.useFakeTimers({now: 1_000_000})
        return () => vi.useRealTimers()
    })

    test("has to wait, and says when it is possible", () => {
        const {element} = showInput({resend: {...resend, left: 2}})
        const button = element.querySelector("button")!
        const status = element.querySelector("[role=status]")!
        expect([button.disabled, button.textContent]).toEqual([true, "Again in 2 seconds"])
        vi.advanceTimersByTime(1000)
        expect(button.textContent).toBe("Again in 1 seconds")
        expect(status.textContent).toBe("")
        vi.advanceTimersByTime(1000)
        expect([button.disabled, button.textContent]).toEqual([false, "Send again"])
        expect(status.textContent).toBe("Send again")
    })

    test("starts to wait anew", () => {
        const {answers, button} = showInput({resend: {...resend, left: 0}})
        const again = button("Send again")
        again.click()
        expect(answers).toEqual([{resend: "true"}])
        expect([again.disabled, again.textContent]).toEqual([true, "Again in 60 seconds"])
    })

    test("keeps time while the page sleeps, and never waits longer than one turn", () => {
        const {element} = showInput({resend: {...resend, left: 500}})
        const button = element.querySelector("button")!
        expect(button.textContent).toBe("Again in 60 seconds")
        vi.setSystemTime(1_000_000 + 45_000)
        document.dispatchEvent(new Event("visibilitychange"))
        expect(button.textContent).toBe("Again in 15 seconds")
    })

    test("leaves no clock behind", () => {
        const {element} = showInput({resend})
        element.remove()
        expect(vi.getTimerCount()).toBe(0)
    })
})

test("offers other channels", async () => {
    const others = [{name: "channel", value: "sms", label: "Use a text message"}]
    const {answers, button} = showInput({others})
    await userEvent.click(button("Use a text message"))
    expect(answers).toEqual([{channel: "sms"}])
})

test("takes data that was there first, and new data later", async () => {
    const element = document.createElement("sequent-otp-input") as HTMLElement & {
        data: OtpInputData
    }
    element.data = {code}
    document.body.append(element)
    expect(element.querySelector("label")?.textContent).toBe("Code")
    element.data = {code: {...code, label: "PIN"}}
    expect(element.querySelectorAll("label")).toHaveLength(1)
    expect(element.querySelector("label")?.textContent).toBe("PIN")
    element.remove()
})
