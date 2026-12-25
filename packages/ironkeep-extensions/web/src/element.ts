// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * What an element has to say: names with their values, which are sent with the form of the page.
 */
export type Values = Record<string, string>

/**
 * Texts by their keys, in the language of the page. `{0}`, `{1}` .. stand for what is only known
 * here.
 */
export type Texts = Partial<Record<string, string>>

/** Of the same button pressed twice: only the first one counts. */
const TWICE_MS = 1000

/**
 * What all our elements have in common.
 *
 * The page sets the property `data`, before or after this code is there, and may set another one
 * later. The element draws it into itself, without a shadow root: so labels, autofill, password
 * managers and the page's own look work as for everything else on the page. When it has an answer,
 * it sends the event `answer` with `Values` in its `detail`.
 */
export abstract class DataElement<Data extends object> extends HTMLElement {
    #data: Data | undefined
    #shown: AbortController | undefined
    #answered = {values: "", at: -Infinity}

    /**
     * One sheet for all elements of a class. A page's policy allows sheets that scripts adopt, but
     * no `<style>`.
     */
    protected abstract readonly sheet: CSSStyleSheet

    /** Draws the element, which is empty. Whatever goes on afterwards ends with the signal. */
    protected abstract show(data: Data, signal: AbortSignal): void

    get data(): Data | undefined {
        return this.#data
    }

    set data(data: Data | undefined) {
        this.#data = data
        if (this.isConnected) this.#start()
    }

    connectedCallback() {
        // Set before this code was there, it hides the one of the class.
        const early = Object.getOwnPropertyDescriptor(this, "data")
        if (early !== undefined) {
            delete (this as {data?: Data}).data
            this.#data = early.value as Data
        }
        this.#start()
    }

    disconnectedCallback() {
        this.#shown?.abort()
        this.replaceChildren()
    }

    #start() {
        this.#shown?.abort()
        this.#shown = new AbortController()
        this.replaceChildren()
        if (this.#data === undefined || this.#data === null) return
        const root = this.getRootNode() as Document | ShadowRoot
        if (!root.adoptedStyleSheets.includes(this.sheet)) root.adoptedStyleSheets.push(this.sheet)
        this.show(this.#data, this.#shown.signal)
    }

    /**
     * Names of the form's fields and buttons that the page need not show, because this element has
     * them.
     */
    get covers(): string[] {
        return this.#data ? this.covered(this.#data) : []
    }

    protected covered(_data: Data): string[] {
        return []
    }

    protected answer(values: Values) {
        const said = JSON.stringify(values)
        const now = performance.now()
        if (said === this.#answered.values && now - this.#answered.at < TWICE_MS) return
        this.#answered = {values: said, at: now}
        this.dispatchEvent(
            new CustomEvent<Values>("answer", {detail: values, bubbles: true, composed: true})
        )
    }
}

/** Rules in a layer, so that the ones of a realm win over them. */
export function sheetOf(css: string): CSSStyleSheet {
    const sheet = new CSSStyleSheet()
    sheet.replaceSync(`@layer sequent {${css}}`)
    return sheet
}

export function define(name: string, element: CustomElementConstructor) {
    if (customElements.get(name) === undefined) customElements.define(name, element)
}

/** Reads a text and fills in its places. Without one the key shows what is missing. */
export function textsOf(texts: Texts | undefined): (key: string, ...values: string[]) => string {
    return (key, ...values) => fill(texts?.[key] ?? key, ...values)
}

export function fill(text: string, ...values: string[]): string {
    return text.replace(/\{(\d+)\}/g, (place, index: string) => values[Number(index)] ?? place)
}

type Child = Node | string | null | undefined | false
type Attributes = Record<string, string | number | boolean | undefined | ((event: Event) => void)>

function complete<E extends Element>(element: E, attributes: Attributes, children: Child[]): E {
    for (const [name, value] of Object.entries(attributes)) {
        if (typeof value === "function") element.addEventListener(name.replace(/^on/, ""), value)
        else if (value === true) element.setAttribute(name, "")
        else if (value !== undefined && value !== false) element.setAttribute(name, String(value))
    }
    element.append(
        ...children.filter((child) => child !== null && child !== undefined && child !== false)
    )
    return element
}

/** An element of HTML, made without any markup: the page's policy forbids that. */
export function h<Tag extends keyof HTMLElementTagNameMap>(
    tag: Tag,
    attributes: Attributes = {},
    ...children: Child[]
): HTMLElementTagNameMap[Tag] {
    return complete(document.createElement(tag), attributes, children)
}

/** The same for pictures. */
export function svg<Tag extends keyof SVGElementTagNameMap>(
    tag: Tag,
    attributes: Attributes = {},
    ...children: Child[]
): SVGElementTagNameMap[Tag] {
    return complete(
        document.createElementNS("http://www.w3.org/2000/svg", tag),
        attributes,
        children
    )
}

const ICONS = {
    switchCamera: [
        "M9.5 5.5h5l1.5 2h2.5A2.5 2.5 0 0 1 21 10v7.5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5V10a2.5 2.5 0 0 1 2.5-2.5H8z",
        "M9 12.5a3 3 0 0 1 5.2-1.6M15 14.5a3 3 0 0 1-5.2 1.6",
        "M14.5 9.5v1.6h-1.6M9.5 17.5v-1.6h1.6",
    ],
    close: ["M5 5l14 14M19 5L5 19"],
    accessibility: [
        "M12 3a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z",
        "M4 8.5c5 1.3 11 1.3 16 0M12 9.5v5m0 0-3.5 6m3.5-6 3.5 6",
    ],
}

export function icon(name: keyof typeof ICONS): SVGSVGElement {
    const lines = ICONS[name].map((d) => svg("path", {d}))
    return svg(
        "svg",
        {class: "sequent-icon", viewBox: "0 0 24 24", "aria-hidden": "true"},
        ...lines
    )
}
