// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import base from "./base.css?inline"
import {DataElement, define, h, sheetOf, type Values} from "./element"

/** `sequent-recaptcha`: asks reCAPTCHA v3 about the person when the form of the page is sent. */
export interface RecaptchaData {
    /** The address of its script, with the key of the site. */
    script: string
    siteKey: string
    /** What the person is about to do, as the server expects it back. */
    action: string
    /** What people read if there is no answer. */
    failed: string
    /** How long an answer may take: 15 seconds if nothing else is said. */
    timeoutMs?: number
}

/** What we use of what the script brings. */
interface Recaptcha {
    ready(then: () => void): void
    execute(siteKey: string, options: {action: string}): PromiseLike<string>
}

/** The field of the form, as the service calls it. */
const ANSWER = "g-recaptcha-response"
const TIMEOUT_MS = 15_000

const recaptcha = () => (window as {grecaptcha?: Recaptcha}).grecaptcha

/** One for the page, also if the element is drawn again. One that failed is not kept. */
let loading: Promise<void> | undefined

function load(address: string): Promise<void> {
    loading ??= new Promise<void>((resolve, reject) => {
        const script = h("script", {src: address, async: true})
        script.addEventListener("load", () => resolve())
        script.addEventListener("error", () => {
            script.remove()
            loading = undefined
            reject(new Error("The script of reCAPTCHA did not come"))
        })
        document.head.append(script)
    })
    return loading
}

async function ask({script, siteKey, action}: RecaptchaData): Promise<string> {
    await load(script)
    const service = recaptcha()
    if (service === undefined) throw new Error("The script of reCAPTCHA did not run")
    await new Promise<void>((resolve) => service.ready(resolve))
    const answer = await service.execute(siteKey, {action})
    if (typeof answer !== "string" || answer === "") throw new Error("reCAPTCHA said nothing")
    return answer
}

function within<T>(time: number, promise: Promise<T>): Promise<T> {
    return new Promise((resolve, reject) => {
        const late = setTimeout(() => reject(new Error("reCAPTCHA takes too long")), time)
        promise.then(resolve, reject).finally(() => clearTimeout(late))
    })
}

export class RecaptchaCheck extends DataElement<RecaptchaData> {
    protected override readonly sheet = SHEET
    /** Is there from the start, so that screen readers notice what comes into it. */
    readonly #failed = h("p", {class: "sequent-error", role: "alert"})

    protected override show({script}: RecaptchaData) {
        this.#failed.textContent = ""
        this.append(this.#failed)
        // The service looks at what people do on the page, so it comes early. If that fails, it is
        // tried again when the form is sent.
        load(script).catch(() => undefined)
    }

    /**
     * The page calls this before it sends the form, and sends what comes back along. An answer
     * counts for two minutes, so nobody asks before.
     */
    async prepare(): Promise<Values> {
        const {data} = this
        if (data === undefined) return {}
        this.#failed.textContent = ""
        try {
            return {[ANSWER]: await within(data.timeoutMs ?? TIMEOUT_MS, ask(data))}
        } catch (error) {
            this.#failed.textContent = data.failed
            throw error
        }
    }
}

const SHEET = sheetOf(base)

define("sequent-recaptcha", RecaptchaCheck)
