// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import base from "./base.css?inline"
import {DataElement, define, h, sheetOf} from "./element"
import css from "./phone-input.css?inline"
import {
    countries,
    countryOf,
    countryOfZone,
    readPhone,
    writePhone,
    type Phone,
} from "./phone/number"

/** `sequent-phone-input`: a phone number with its country. */
export interface PhoneInputData {
    /** The name of the number, which is sent as `+34612345678`. */
    name: string
    /** The name of the country, which is sent as `es`: `country_code` if nothing else is said. */
    countryName?: string
    label: string
    /** For the list of countries. */
    countryLabel: string
    /** The number that is known already. */
    value?: string
    /** Which country to begin with. Without it the time zone decides. */
    country?: string
    required?: boolean
    /** What the whole number has to look like, as in the user profile of the realm. */
    pattern?: string
    /** Said about a number that does not look like that. */
    invalid?: string
    help?: string
    /** What is wrong with the last one. */
    error?: string
    /**
     * The label of a button that sends the answer. Without it the number goes out with the form
     * around the element.
     */
    submit?: string
}

const COUNTRY_NAME = "country_code"

export class PhoneInput extends DataElement<PhoneInputData> {
    protected override readonly sheet = SHEET

    protected override covered({name, countryName = COUNTRY_NAME}: PhoneInputData): string[] {
        return [name, countryName]
    }

    protected override show(data: PhoneInputData) {
        const {name, countryName = COUNTRY_NAME, required = false} = data
        const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
        const first = countryOf(data.country) ?? countryOfZone(zone)
        let phone: Phone = data.value
            ? readPhone(data.value, first)
            : {country: first, national: ""}

        const select = h(
            "select",
            {
                class: "sequent-control",
                autocomplete: "tel-country-code",
                "aria-label": data.countryLabel,
            },
            h("option", {value: ""}, "+"),
            ...options(this.lang || document.documentElement.lang)
        )
        const described = [data.help && "sequent-phone-help", data.error && "sequent-phone-error"]
        const input = h("input", {
            class: "sequent-control",
            id: "sequent-phone",
            type: "tel",
            // The whole number: which part of it belongs to the country is found out here.
            autocomplete: "tel",
            required,
            value: phone.national,
            "aria-invalid": !!data.error && "true",
            "aria-describedby": described.filter(Boolean).join(" ") || undefined,
        })
        const number = h("input", {type: "hidden", name})
        const country = h("input", {type: "hidden", name: countryName})

        const matches = data.pattern === undefined ? undefined : whole(data.pattern)
        const update = () => {
            select.value = phone.country?.id ?? ""
            number.value = writePhone(phone)
            country.value = phone.country?.id.toLowerCase() ?? ""
            const wrong = number.value !== "" && matches?.test(number.value) === false
            input.setCustomValidity(wrong ? (data.invalid ?? data.label) : "")
        }
        input.addEventListener("input", () => {
            // While somebody types, the text stays as it is, and only the country follows it.
            phone = readPhone(input.value, countryOf(select.value))
            update()
        })
        input.addEventListener("change", () => {
            if (phone.country !== undefined) input.value = phone.national
        })
        select.addEventListener("change", () => {
            // The same digits in another country, even after a number that said which one it is of.
            const chosen = countryOf(select.value)
            phone = readPhone(phone.national, chosen)
            input.value = phone.national
            update()
            input.focus()
        })
        const send = () => {
            if (input.reportValidity()) {
                this.answer({[name]: number.value, [countryName]: country.value})
            }
        }
        if (data.submit !== undefined) {
            input.addEventListener("keydown", (event) => {
                if (event.key !== "Enter") return
                event.preventDefault()
                input.dispatchEvent(new Event("change"))
                send()
            })
        }
        update()

        this.append(
            h(
                "div",
                {class: "sequent-stack"},
                h(
                    "div",
                    {},
                    h("label", {class: "sequent-label", for: "sequent-phone"}, data.label),
                    // Numbers are written from left to right in every language.
                    h("div", {class: "sequent-phone", dir: "ltr"}, select, input, number, country),
                    !!data.help &&
                        h("p", {class: "sequent-help", id: "sequent-phone-help"}, data.help),
                    !!data.error &&
                        h(
                            "p",
                            {class: "sequent-error", id: "sequent-phone-error", role: "alert"},
                            data.error
                        )
                ),
                data.submit !== undefined &&
                    h(
                        "button",
                        {type: "button", class: "sequent-button primary", onclick: send},
                        data.submit
                    )
            )
        )
    }
}

/** All countries by their names in a language, in its order. */
function options(language: string): HTMLOptionElement[] {
    let names: Intl.DisplayNames | undefined
    try {
        names = new Intl.DisplayNames([language || navigator.language], {type: "region"})
    } catch {
        // The page has a language that no browser knows. Codes will do.
    }
    return countries
        .map(({id, code}) => ({id, code, name: names?.of(id) ?? id}))
        .sort((a, b) => a.name.localeCompare(b.name, names?.resolvedOptions().locale))
        .map(({id, code, name}) => h("option", {value: id}, `${name} (+${code})`))
}

/**
 * A pattern as browsers read it in a field: it is about the whole value. A wrong one checks
 * nothing.
 */
function whole(pattern: string): RegExp | undefined {
    try {
        return new RegExp(`^(?:${pattern})$`, "v")
    } catch {
        return undefined
    }
}

const SHEET = sheetOf(base + css)

define("sequent-phone-input", PhoneInput)
