// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {memo, useMemo} from "react"
import {kcSanitize} from "keycloakify/lib/kcSanitize"
import type {I18n} from "./i18n"

const BLOCK_TAGS = ["div", "section", "article", "ul", "ol"]

/**
 * Sanitized HTML that is written into the page once. keycloakify's msg() gives React a new
 * `dangerouslySetInnerHTML` object on every call, and React 19 then writes innerHTML again on every
 * render, even when the text is the same. A page that re-renders every second for a countdown, or
 * on every typed digit, replaced its lines each time: a phone browser detected the address in them
 * anew and underlined it a moment later, so the line re-wrapped. Here the HTML is written only
 * when it changes.
 */
export const HtmlText = memo(function HtmlText(props: {html: string; msgKey?: string}) {
    const {html, msgKey} = props
    // The element keycloakify picks: a block inside a span would be invalid.
    const Element =
        html.includes(">") && BLOCK_TAGS.some((tag) => html.includes(`<${tag}`)) ? "div" : "span"
    return <Element data-kc-msg={msgKey} dangerouslySetInnerHTML={{__html: html}} />
})

/** The page's messages, with msg() and advancedMsg() rendered as {@link HtmlText}. */
export function useStableMessages(i18n: I18n): I18n {
    return useMemo(
        () => ({
            ...i18n,
            msg: (key, ...args) => (
                <HtmlText msgKey={key} html={kcSanitize(i18n.msgStr(key, ...args))} />
            ),
            advancedMsg: (key, ...args) => (
                <HtmlText msgKey={key} html={kcSanitize(i18n.advancedMsgStr(key, ...args))} />
            ),
        }),
        [i18n]
    )
}
