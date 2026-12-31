// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {COUNTRIES, ZONES} from "./countries"

export interface Country {
    /** Two capitals, as in ISO 3166. */
    id: string
    code: string
    /** What comes before a number inside of the country only, such as the `0` in `0171`. */
    trunk: string
    /** How many digits a mobile number has without the trunk prefix. */
    digits: number
}

export const countries: Country[] = COUNTRIES.trim()
    .split(/\s+/)
    .map((entry) => {
        const [, id = "", code = "", trunk = "", digits] =
            /^(..)(\d+)\/(\d*)\/(\d+)$/.exec(entry) ?? []
        return {id, code, trunk, digits: Number(digits)}
    })

export const countryOf = (id: string | undefined) =>
    countries.find((country) => country.id === id?.toUpperCase())

/** The country that people with this time zone are probably in. */
export function countryOfZone(zone: string): Country | undefined {
    let id: string | undefined
    for (const word of ZONES.trim().split(/\s+/)) {
        if (word.length === 2) id = word
        else if (word === zone) return countryOf(id)
    }
    return undefined
}

/** A number with its country, as far as that can be told. */
export interface Phone {
    country: Country | undefined
    /** Digits after the calling code. */
    national: string
}

/**
 * Reads what somebody typed, pasted or had filled in: `+34 612 345 678`, `0034612345678`, or
 * `0171 1234567` inside of the chosen country.
 */
export function readPhone(text: string, chosen: Country | undefined): Phone {
    const digits = text.replace(/\D/g, "")
    const abroad = /^\D*\+/.test(text) ? digits : digits.startsWith("00") ? digits.slice(2) : ""
    if (abroad !== "") {
        const fits = countries.filter(({code}) => abroad.startsWith(code))
        const longest = Math.max(...fits.map(({code}) => code.length))
        const best = fits.filter(({code}) => code.length === longest)
        // A choice that is right already stays: Canada has the code of the United States.
        const country = best.find(({id}) => id === chosen?.id) ?? best[0]
        // Some write +44 (0)20.
        const rest = abroad.slice(country?.code.length ?? 0)
        return {country, national: country === undefined ? rest : withoutTrunk(rest, country)}
    }
    if (chosen === undefined) return {country: undefined, national: digits}
    const {code} = chosen
    const whole = digits.startsWith(code) && digits.length >= code.length + chosen.digits
    return {
        country: chosen,
        national: withoutTrunk(whole ? digits.slice(code.length) : digits, chosen),
    }
}

function withoutTrunk(digits: string, {trunk, digits: usual}: Country): string {
    if (trunk === "" || !digits.startsWith(trunk)) return digits
    // No number begins with a zero where that is the prefix. Others are part of a number as well.
    return trunk === "0" || digits.length > usual ? digits.slice(trunk.length) : digits
}

/** As it is stored: `+34612345678`, or nothing without a number. */
export function writePhone({country, national}: Phone): string {
    return national === "" ? "" : `+${country?.code ?? ""}${national}`
}
