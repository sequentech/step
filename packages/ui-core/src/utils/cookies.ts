// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const DOMAIN_PROBE_COOKIE = "DOMAIN_PROBE"

const USER_LANGUAGE = "USER_LANGUAGE"
const LOCALE_SHAPE = /^[A-Za-z][A-Za-z0-9_-]*$/

export function getValueFromCookie(cookieName: string) {
    const cookies = Object.fromEntries(document.cookie.split("; ").map((c) => c.split("=")))
    const value = cookies[cookieName]

    if (cookieName === USER_LANGUAGE && value) {
        let decoded: string
        try {
            decoded = decodeURIComponent(value)
        } catch {
            return undefined
        }
        return LOCALE_SHAPE.test(decoded) ? decoded : undefined
    }

    return value || undefined
}

/** Whether the browser lets this page set cookies for the domain. */
const acceptsCookiesFor = (domain: string): boolean => {
    const probe = `; Path=/; SameSite=Lax; Domain=${domain}`
    document.cookie = `${DOMAIN_PROBE_COOKIE}=1${probe}`
    const accepted = getValueFromCookie(DOMAIN_PROBE_COOKIE) !== undefined
    document.cookie = `${DOMAIN_PROBE_COOKIE}=${probe}; Max-Age=0`
    return accepted
}

/**
 * The parent domain that the current host shares with the other portals. The
 * browser refuses the ones that belong to nobody, such as "com" or "co.uk", so
 * the shortest domain it accepts is that one. This saves every page from
 * downloading the list of them.
 */
const getParentDomain = (): string | undefined => {
    const labels = window.location.hostname.split(".")
    for (let length = 2; length <= labels.length; length++) {
        const domain = labels.slice(-length).join(".")
        if (acceptsCookiesFor(domain)) {
            return domain
        }
    }
    return undefined
}

export function setCookie(name: string, value: string) {
    const domain = getParentDomain()

    let cookie =
        `${encodeURIComponent(name)}=${encodeURIComponent(value)}` + `; Path=/` + `; SameSite=Lax`

    if (domain) {
        cookie += `; Domain=${domain}`
    }

    if (window.location.protocol === "https:") {
        cookie += `; Secure`
    }

    document.cookie = cookie
}
