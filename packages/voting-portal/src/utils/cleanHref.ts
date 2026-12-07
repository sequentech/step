// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Keycloak refuses a redirect URI whose query carries any of these. The portal uses the adapter's
 * fragment response mode, so in the query they are only ever leftovers, never a real callback.
 */
export const OIDC_RESPONSE_PARAMS: ReadonlyArray<string> = [
    "code",
    "state",
    "session_state",
    "iss",
    "error",
    "error_description",
    "error_uri",
]

const isOidcResponseParam = (component: string): boolean => {
    const separatorIndex = component.indexOf("=")
    const rawName = separatorIndex === -1 ? component : component.slice(0, separatorIndex)
    try {
        return OIDC_RESPONSE_PARAMS.includes(decodeURIComponent(rawName.replaceAll("+", " ")))
    } catch {
        return false
    }
}

/**
 * The given URL (the current one by default) without OIDC response parameters in its query. The
 * path, the other query parameters and the hash stay as they were; a clean URL comes back as is.
 */
export const getCleanHref = (href: string = window.location.href): string => {
    let url: URL
    try {
        url = new URL(href)
    } catch {
        return href
    }

    const components = url.search.replace(/^\?/, "").split("&")
    if (!components.some(isOidcResponseParam)) {
        return href
    }

    const kept = components.filter((component) => component && !isOidcResponseParam(component))
    url.search = kept.length > 0 ? `?${kept.join("&")}` : ""
    return url.toString()
}
