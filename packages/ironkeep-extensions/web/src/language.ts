// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {ownersDomain} from "./accessibility/settings"
import {DataElement, define, sheetOf} from "./element"

/** `sequent-language`: tells the portals which language somebody chooses on a page. */
export interface LanguageData {
    /** Where the portals look. */
    cookie: string
    /** The language of the page, if the portals have to go on with it whatever the browser likes. */
    language?: string
}

/** The parameter of the links for the languages of a page. */
const PARAMETER = "kc_locale"

/** What the portals call a language: without a region, and Catalan by a name of their own. */
export function ofPortal(tag: string): string | undefined {
    const primary = /^[a-z]{2,8}/.exec(tag.toLowerCase())?.[0]
    return primary === "ca" ? "cat" : primary
}

/** Until the browser is closed, and for all sites of the same owner, because the portals have other names than this server. */
function storeCookie(cookie: string, value: string) {
    const rest = `Path=/; SameSite=Lax${location.protocol === "https:" ? "; Secure" : ""}`
    const probe = `${cookie}_PROBE`
    const domain = ownersDomain(location.hostname, (name) => {
        document.cookie = `${probe}=1; Domain=${name}; ${rest}`
        const kept = document.cookie.includes(`${probe}=`)
        document.cookie = `${probe}=; Max-Age=0; Domain=${name}; ${rest}`
        return kept
    })
    document.cookie = `${cookie}=${value}; ${domain === undefined ? "" : `Domain=${domain}; `}${rest}`
}

export class Language extends DataElement<LanguageData> {
    protected override readonly sheet = SHEET

    protected override show({cookie, language}: LanguageData, signal: AbortSignal) {
        const tell = (tag: string | null | undefined) => {
            const name = tag ? ofPortal(tag) : undefined
            if (name !== undefined) storeCookie(cookie, name)
        }
        tell(language)
        const onClick = ({target}: Event) => {
            const link = target instanceof Element ? target.closest("a") : null
            tell(link && new URL(link.href, location.href).searchParams.get(PARAMETER))
        }
        // Before the page goes there
        document.addEventListener("click", onClick, {capture: true, signal})
    }
}

/** There is nothing to see, so what holds it on the login pages takes no place. */
const SHEET = sheetOf(".ik-login-widget:has(> sequent-language) { display: none; }")

define("sequent-language", Language)
