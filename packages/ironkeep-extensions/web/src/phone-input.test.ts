// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, describe, expect, test} from "vitest"
import {userEvent} from "vitest/browser"
import type {PhoneInputData} from "./phone-input"
import "./phone-input"
import {countries, countryOf, countryOfZone, readPhone, writePhone} from "./phone/number"
import {applyPolicy, show} from "./testing"

const broken = applyPolicy()
afterEach(() => expect(broken).toEqual([]))

describe("a number", () => {
    test.each([
        ["0612345678", "FR", "+33612345678"],
        ["612 34 56 78", "ES", "+34612345678"],
        ["0171 1234567", "DE", "+491711234567"],
        ["0917 123 4567", "PH", "+639171234567"],
        ["639171234567", "PH", "+639171234567"],
        ["06 1234 5678", "IT", "+390612345678"],
        ["(201) 555-0123", "US", "+12015550123"],
        ["1 201 555 0123", "US", "+12015550123"],
        ["89123456789", "RU", "+79123456789"],
        ["+34 612 345 678", "PH", "+34612345678"],
        ["0034612345678", "PH", "+34612345678"],
        ["+44 (0)20 7946 0018", "PH", "+442079460018"],
        ["01 23 45 67 89", "CI", "+2250123456789"],
        ["9112345678", "IN", "+919112345678"],
        ["", "ES", ""],
    ])("%s in %s is %s", (text, country, number) => {
        expect(writePhone(readPhone(text, countryOf(country)))).toBe(number)
    })

    test("keeps the country that was chosen, if it can be", () => {
        expect(readPhone("+1 416 555 0123", countryOf("CA")).country?.id).toBe("CA")
        expect(readPhone("+1 416 555 0123", countryOf("ES")).country?.id).toBe("US")
        expect(readPhone("+44 20", undefined).country?.id).toBe("GB")
        expect(readPhone("+7 912", undefined).country?.id).toBe("RU")
    })
})

test("knows countries and where time zones are", () => {
    expect(countries.length).toBeGreaterThan(240)
    expect(countries.every(({id, code, digits}) => id && code && digits > 0)).toBe(true)
    const of = (zone: string) => countryOfZone(zone)?.id
    expect(["Europe/Madrid", "Asia/Dubai", "Asia/Manila", "Asia/Calcutta"].map(of)).toEqual([
        "ES",
        "AE",
        "PH",
        "IN",
    ])
    expect(of("UTC")).toBeUndefined()
})

describe("the field", () => {
    const data: PhoneInputData = {
        name: "phone",
        label: "Phone",
        countryLabel: "Country",
        country: "ES",
        submit: "Go on",
    }
    const showInput = (given: Partial<PhoneInputData> = {}) => {
        const shown = show("sequent-phone-input", {...data, ...given})
        const input = shown.element.querySelector<HTMLInputElement>("input[type=tel]")!
        return {...shown, input, select: shown.element.querySelector("select")!}
    }

    test("answers with the whole number and the country", async () => {
        const {answers, button, input} = showInput()
        await userEvent.type(input, "612 345 678")
        await userEvent.click(button("Go on"))
        expect(answers).toEqual([{phone: "+34612345678", country_code: "es"}])
        expect(input.value).toBe("612345678")
    })

    test("follows a number that says which country it is of", async () => {
        const {answers, input, select} = showInput()
        await userEvent.type(input, "+639171234567{Enter}")
        expect(select.value).toBe("PH")
        expect(answers).toEqual([{phone: "+639171234567", country_code: "ph"}])
    })

    test("takes the number that is known, and another country", async () => {
        const {element, input, select} = showInput({value: "+639171234567"})
        expect([select.value, input.value]).toEqual(["PH", "9171234567"])
        await userEvent.selectOptions(select, "ES")
        const sent = Array.from(element.querySelectorAll<HTMLInputElement>("input[type=hidden]"))
        expect(sent.map(({name, value}) => [name, value])).toEqual([
            ["phone", "+349171234567"],
            ["country_code", "es"],
        ])
    })

    test("is not sent if the number is missing or has the wrong pattern", async () => {
        const {answers, button, input} = showInput({
            required: true,
            pattern: "\\+34\\d{9}",
            invalid: "No number of Spain",
        })
        await userEvent.click(button("Go on"))
        await userEvent.type(input, "612")
        expect(input.validationMessage).toBe("No number of Spain")
        await userEvent.click(button("Go on"))
        expect(answers).toEqual([])
        await userEvent.type(input, "345678")
        await userEvent.click(button("Go on"))
        expect(answers).toHaveLength(1)
    })

    test("goes out with the form that it stands in", () => {
        const {element} = showInput({value: "+34612345678"})
        const form = document.createElement("form")
        element.replaceWith(form)
        form.append(element)
        expect(Array.from(new FormData(form).entries())).toEqual([
            ["phone", "+34612345678"],
            ["country_code", "es"],
        ])
        form.remove()
    })
})
