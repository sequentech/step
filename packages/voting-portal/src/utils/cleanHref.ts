// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** Keycloak refuses a redirect URI that carries any of these in its query or its hash. */
export const OIDC_RESPONSE_PARAMS: ReadonlyArray<string> = [
    "code",
    "state",
    "session_state",
    "iss",
    "error",
    "error_description",
    "error_uri",
]

const paramName = (component: string): string | undefined => {
    const first = new URLSearchParams(component).keys().next()
    return first.done ? undefined : first.value
}

const isOidcResponseParam = (component: string): boolean => {
    const name = paramName(component)
    return name !== undefined && OIDC_RESPONSE_PARAMS.includes(name)
}

// A query ("?…") or hash ("#…") without its OIDC response parameters, or as it was when it has none.
const withoutOidcResponseParams = (part: string): string => {
    const components = part.slice(1).split("&")
    if (!components.some(isOidcResponseParam)) {
        return part
    }
    const kept = components.filter((component) => component && !isOidcResponseParam(component))
    return kept.length > 0 ? `${part[0]}${kept.join("&")}` : ""
}

// keycloak-js reads a hash with code or error, and state, as its callback, and removes it itself.
const isAdapterCallback = (hash: string): boolean => {
    const params = new URLSearchParams(hash.slice(1))
    return Boolean((params.get("code") || params.get("error")) && params.get("state"))
}

const clean = (href: string, keepAdapterCallback: boolean): string => {
    let url: URL
    try {
        url = new URL(href)
    } catch {
        return href
    }

    const search = withoutOidcResponseParams(url.search)
    const hash =
        keepAdapterCallback && isAdapterCallback(url.hash)
            ? url.hash
            : withoutOidcResponseParams(url.hash)
    if (search === url.search && hash === url.hash) {
        return href
    }
    url.search = search
    url.hash = hash
    return url.toString()
}

/**
 * The given URL (the current one by default) without OIDC response parameters in its query or its
 * hash, to send as a redirect URI. Everything else stays as it was; a clean URL comes back as is.
 */
export const getCleanHref = (href: string = window.location.href): string => clean(href, false)

/**
 * Like {@link getCleanHref}, for the address bar before keycloak-js starts: it keeps a hash that
 * keycloak-js reads as its callback.
 */
export const getCleanHrefBeforeInit = (href: string = window.location.href): string =>
    clean(href, true)

/** Puts {@link getCleanHrefBeforeInit}'s URL in the address bar, when it differs. */
export const cleanAddressBarBeforeInit = (): void => {
    const cleanHref = getCleanHrefBeforeInit()
    if (cleanHref !== window.location.href) {
        window.history.replaceState(window.history.state, "", cleanHref)
    }
}
