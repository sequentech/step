// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {onTestFinished} from "vitest"
import type {DataElement, Values} from "./element"

declare const POLICY: string

/**
 * The rules of the real page, as far as the runner of the tests can live with them. They stay for
 * the whole file.
 */
export function applyPolicy(): string[] {
    const broken: string[] = []
    document.addEventListener("securitypolicyviolation", (event) => {
        broken.push(`${event.violatedDirective}: ${event.blockedURI} ${event.sample}`)
    })
    const meta = document.createElement("meta")
    meta.httpEquiv = "Content-Security-Policy"
    meta.content = POLICY
    document.head.append(meta)
    return broken
}

/** Puts an element on the page as the server's pages do, and keeps what it answers. */
export function show<Data extends object>(name: string, data: Data) {
    const element = document.createElement(name) as DataElement<Data>
    const answers: Values[] = []
    element.addEventListener("answer", (event) => {
        answers.push((event as CustomEvent<Values>).detail)
    })
    Object.assign(element, {data, texts: {}})
    document.body.append(element)
    onTestFinished(() => element.remove())
    const button = (label: string) => {
        const found = Array.from(element.querySelectorAll("button")).find(
            (one) => (one.getAttribute("aria-label") ?? one.textContent) === label
        )
        if (found === undefined) throw new Error(`There is no button "${label}"`)
        return found
    }
    return {element, answers, button}
}
