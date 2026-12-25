// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * What people can change, with the attribute of `<html>` that says so. The voting portal has the
 * same cookie and the same attributes, so that a choice made in one place holds in the other.
 */
export const SETTINGS = {
    textSize: {attribute: "data-a11y-text-size", values: ["default", "large", "larger"]},
    contrast: {attribute: "data-a11y-contrast", values: ["default", "high"]},
    textSpacing: {attribute: "data-a11y-text-spacing", values: ["default", "wide"]},
    motion: {attribute: "data-a11y-motion", values: ["default", "reduced"]},
} as const

export type Setting = keyof typeof SETTINGS
export type Choices = Partial<Record<Setting, string>>

export const NAMES = Object.keys(SETTINGS) as Setting[]
export const COOKIE = "USER_ACCESSIBILITY"

/** Reads a cookie. What is not known is dropped: anybody can write one. */
export function parseChoices(cookies: string): Choices {
    // The last one with this name has the widest path, which is the one that is written here.
    const entry = cookies
        .split(";")
        .map((one) => one.trim())
        .findLast((one) => one.startsWith(`${COOKIE}=`))
    let stored: unknown
    try {
        stored = JSON.parse(decodeURIComponent(entry?.slice(COOKIE.length + 1) ?? ""))
    } catch {
        return {}
    }
    if (typeof stored !== "object" || stored === null) return {}
    const known = Object.entries(stored).filter(
        ([name, value]) =>
            Object.hasOwn(SETTINGS, name) &&
            (SETTINGS[name as Setting].values as readonly unknown[]).includes(value)
    )
    return Object.fromEntries(known)
}

export const readChoices = () => parseChoices(document.cookie)

/** For all sites of the same owner, because the portal has another name than this server. */
export function storeChoices(choices: Choices) {
    const value = Object.keys(choices).length === 0 ? "" : JSON.stringify(choices)
    const rest = `Path=/; SameSite=Lax${location.protocol === "https:" ? "; Secure" : ""}`
    const domain = ownersDomain(location.hostname, (name) => {
        const probe = `${COOKIE}_PROBE`
        document.cookie = `${probe}=1; Domain=${name}; ${rest}`
        const kept = document.cookie.includes(`${probe}=`)
        document.cookie = `${probe}=; Max-Age=0; Domain=${name}; ${rest}`
        return kept
    })
    const scope = domain === undefined ? "" : `Domain=${domain}; `
    document.cookie = `${COOKIE}=${encodeURIComponent(value)}; ${scope}${rest}`
}

/**
 * The shortest part of a name that a cookie can be for. Browsers have the list of names that belong
 * to nobody, such as `co.uk`, and refuse them.
 */
export function ownersDomain(host: string, takes: (name: string) => boolean): string | undefined {
    // An address is no name, and has no owner.
    if (/^[\d.]+$|:/.test(host)) return undefined
    const labels = host.split(".")
    for (let from = labels.length - 2; from >= 0; from--) {
        const name = labels.slice(from).join(".")
        if (takes(name)) return name
    }
    return undefined
}

/** What the device asks for, until somebody chooses something else here. */
export function currentSettings(choices: Choices): Record<Setting, string> {
    const wants = (query: string) => matchMedia(query).matches
    return {
        textSize: "default",
        contrast: wants("(prefers-contrast: more)") ? "high" : "default",
        textSpacing: "default",
        motion: wants("(prefers-reduced-motion: reduce)") ? "reduced" : "default",
        ...choices,
    }
}

export function applySettings(settings: Record<Setting, string>, root = document.documentElement) {
    for (const name of NAMES) {
        const {attribute} = SETTINGS[name]
        if (settings[name] === "default") root.removeAttribute(attribute)
        else root.setAttribute(attribute, settings[name])
    }
}
