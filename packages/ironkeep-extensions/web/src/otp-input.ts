// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import base from "./base.css?inline"
import {DataElement, define, fill, h, sheetOf} from "./element"
import css from "./otp-input.css?inline"

/** `sequent-otp-input`: a code from a message, and the ways to get another one. */
export interface OtpInputData {
    /**
     * The field for the code. Without it the element has only the buttons, for pages that have the
     * field already.
     */
    code?: {
        /** `code` if nothing else is said. */
        name?: string
        label: string
        /** How many characters it has: 6 if nothing else is said. */
        length?: number
        /** Letters too. They are written as capitals. */
        alphanumeric?: boolean
        /** What is wrong with the last one. */
        error?: string
        /** The label of the button that sends it. */
        submit: string
    }
    resend?: {
        /** The answer is this name with the value `true`: `resend` if nothing else is said. */
        name?: string
        label: string
        /** The label while nobody can ask again, with `{0}` for the seconds. */
        wait: string
        /** How long to wait after a message. */
        seconds: number
        /**
         * How long it still takes, as the server counts it. It is `seconds` if a message has just
         * been sent.
         */
        left: number
    }
    /** Other channels, and whatever else has a button here. */
    others?: {name: string; value: string; label: string}[]
}

const CODE_LENGTH = 6
const CODE_NAME = "code"
const RESEND_NAME = "resend"

/** What a pasted or typed text has of a code: people copy spaces and dashes along. */
export function cleanCode(text: string, length: number, alphanumeric = false): string {
    const clean = alphanumeric
        ? text.replace(/[^\p{L}\p{N}]/gu, "").toUpperCase()
        : text.replace(/\D/g, "")
    return clean.slice(0, length)
}

/** Whole seconds until a time, never less than none. */
export function secondsUntil(end: number, now: number): number {
    return Math.max(Math.ceil((end - now) / 1000), 0)
}

export class OtpInput extends DataElement<OtpInputData> {
    protected override readonly sheet = SHEET

    protected override covered({code, resend, others = []}: OtpInputData): string[] {
        return [
            ...(code === undefined ? [] : [code.name ?? CODE_NAME]),
            ...(resend === undefined ? [] : [resend.name ?? RESEND_NAME]),
            ...others.map(({name}) => name),
        ]
    }

    protected override show({code, resend, others = []}: OtpInputData, signal: AbortSignal) {
        const content = h("div", {class: "sequent-stack"})
        if (code !== undefined) content.append(...this.#code(code, signal))
        if (resend !== undefined) content.append(...this.#resend(resend, signal))
        for (const {name, value, label} of others) {
            const send = () => this.answer({[name]: value})
            content.append(
                h("button", {type: "button", class: "sequent-button quiet", onclick: send}, label)
            )
        }
        this.append(content)
        // Only now: what is not in the page takes no focus.
        if (code !== undefined) this.querySelector("input")?.focus()
    }

    /**
     * One field that looks like boxes. Phones fill in the code of a message, screen readers say one
     * field instead of six, and pasting, undoing and correcting work as everywhere.
     */
    #code(code: NonNullable<OtpInputData["code"]>, signal: AbortSignal): HTMLElement[] {
        const {name = CODE_NAME, length = CODE_LENGTH, alphanumeric = false} = code
        const boxes = Array.from({length}, () => h("span", {class: "sequent-otp-box"}))
        const wrong = code.error !== undefined && code.error !== ""
        const input = h("input", {
            class: "sequent-otp-field",
            id: "sequent-otp",
            type: "text",
            inputmode: alphanumeric ? "text" : "numeric",
            autocomplete: "one-time-code",
            autocapitalize: alphanumeric ? "characters" : "off",
            autocorrect: "off",
            spellcheck: "false",
            required: true,
            pattern: alphanumeric ? `[\\p{L}\\p{N}]{${length}}` : `\\d{${length}}`,
            "aria-invalid": wrong && "true",
            "aria-describedby": wrong && "sequent-otp-error",
        })
        const draw = () => {
            const focused = document.activeElement === input || input.matches(":focus")
            const at = Math.min(input.selectionStart ?? 0, length - 1)
            boxes.forEach((box, index) => {
                box.textContent = input.value[index] ?? ""
                box.toggleAttribute("data-current", focused && index === at)
            })
        }
        const typed = (event: Event) => {
            // Until an input method is done, the text belongs to it.
            if (event instanceof InputEvent && event.isComposing) return
            const clean = (text: string) => cleanCode(text, length, alphanumeric)
            const value = clean(input.value)
            if (value !== input.value) {
                const caret = clean(input.value.slice(0, input.selectionStart ?? undefined)).length
                input.value = value
                input.setSelectionRange(caret, caret)
            }
            draw()
            if (value.length === length && input.selectionStart === length) submit.focus()
        }
        for (const event of ["input", "compositionend"]) input.addEventListener(event, typed)
        for (const event of ["focus", "blur"]) input.addEventListener(event, draw)
        document.addEventListener("selectionchange", draw, {signal})
        // The text is not where it seems to be: a click on a box means its character.
        input.addEventListener("click", (event) => {
            const at = Math.floor((event.offsetX / input.clientWidth) * length)
            const from = Math.min(Math.max(at, 0), input.value.length)
            input.setSelectionRange(from, Math.min(from + 1, input.value.length))
            draw()
        })

        const send = () => {
            // A code that is too short would only use up one of the attempts.
            if (input.reportValidity()) this.answer({[name]: input.value})
        }
        input.addEventListener("keydown", (event) => {
            if (event.key !== "Enter") return
            // Not the form of the page, which knows nothing of this field.
            event.preventDefault()
            send()
        })
        const submit = h(
            "button",
            {type: "button", class: "sequent-button primary", onclick: send},
            code.submit
        )
        // Codes are written from left to right in every language.
        const field = h(
            "div",
            {class: "sequent-otp", dir: "ltr"},
            h("div", {class: "sequent-otp-boxes", "aria-hidden": "true"}, ...boxes),
            input
        )
        return [
            h(
                "div",
                {},
                h("label", {class: "sequent-label", for: "sequent-otp"}, code.label),
                field,
                wrong &&
                    h(
                        "p",
                        {class: "sequent-error", id: "sequent-otp-error", role: "alert"},
                        code.error
                    )
            ),
            submit,
        ]
    }

    /** The server refuses to send again too early anyway: this says how long it takes. */
    #resend(resend: NonNullable<OtpInputData["resend"]>, signal: AbortSignal): HTMLElement[] {
        const {name = RESEND_NAME, label, wait, seconds} = resend
        const button = h("button", {type: "button", class: "sequent-button sequent-otp-resend"})
        // Said once when it is time, not every second.
        const status = h("span", {class: "sequent-hidden", role: "status"})
        let end = 0
        let timer: ReturnType<typeof setTimeout> | undefined
        const tick = () => {
            clearTimeout(timer)
            const left = secondsUntil(end, Date.now())
            const waited = button.disabled && left === 0
            button.disabled = left > 0
            button.textContent = left > 0 ? fill(wait, String(left)) : label
            if (waited) status.textContent = label
            // At the next change by the clock, because a browser lets a page in the background
            // sleep.
            if (left > 0) timer = setTimeout(tick, (end - Date.now()) % 1000 || 1000)
        }
        const start = (left: number) => {
            const known = Number.isFinite(left) ? Math.min(Math.max(left, 0), seconds) : 0
            end = Date.now() + known * 1000
            status.textContent = ""
            tick()
        }
        button.addEventListener("click", () => {
            this.answer({[name]: "true"})
            // Every request counts, also one that fails, as it does for the server.
            start(seconds)
        })
        const seen = () => {
            if (!document.hidden) tick()
        }
        document.addEventListener("visibilitychange", seen, {signal})
        signal.addEventListener("abort", () => clearTimeout(timer))
        start(resend.left)
        return [button, status]
    }
}

const SHEET = sheetOf(base + css)

define("sequent-otp-input", OtpInput)
