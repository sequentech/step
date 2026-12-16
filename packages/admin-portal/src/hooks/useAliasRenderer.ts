// SPDX-FileCopyrightText: 2024 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {translateFromPresentation} from "@sequentech/ui-core"
import {useCallback} from "react"
import {useTranslation} from "react-i18next"
import {configuredLanguage, valueInAnyLanguage} from "./usePresentationName"

export const MISSING_ALIAS = "-"

const isPlainObject = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

/**
 * The suffix a record's labels give its display name in `language`: the
 * localized suffix written at import for a companion event (FTL, ERT) in
 * `labels.display_name_suffix_i18n`, in the interface language, else in
 * English; otherwise the ERT event's signed `labels.display_name_suffix`.
 * Read from the labels only, never guessed from a name.
 */
const displaySuffixOf = (labels: unknown, language?: string): string | undefined => {
    if (!isPlainObject(labels)) return undefined
    const text = (value: unknown) =>
        typeof value === "string" && value.trim() !== "" ? value.trim() : undefined
    const localized = labels.display_name_suffix_i18n
    if (isPlainObject(localized)) {
        const base = language?.split(/[-_]/)[0]
        const found =
            (language ? text(localized[language]) : undefined) ??
            (base ? text(localized[base]) : undefined) ??
            text(localized.en)
        if (found) return found
    }
    return text(labels.display_name_suffix)
}

/**
 * A record's display name with the suffix its labels carry (see
 * `displaySuffixOf`): "COMELEC 2028 (Final Test)", "COMELEC 2028 (ERT)".
 * A name that already ends with the suffix is left as it is.
 */
export const withDisplaySuffix = (
    name: string,
    item: Record<string, unknown>,
    language?: string
): string => {
    const suffix = displaySuffixOf(item.labels, language)
    if (!suffix || name === MISSING_ALIAS) return name
    return name.trimEnd().endsWith(suffix) ? name : `${name} ${suffix}`
}

export function useAliasRenderer() {
    const {i18n} = useTranslation()

    // Fallback order: the interface language, then the given default language or
    // the record's own, then English, then any language the record has.
    const aliasRenderer = useCallback(
        (item: unknown, defaultLang?: string) => {
            const t = (x: any) => {
                const fallback = defaultLang ?? configuredLanguage(x)
                return (
                    translateFromPresentation(x, "alias", i18n.language) ||
                    translateFromPresentation(x, "name", i18n.language) ||
                    (fallback
                        ? translateFromPresentation(x, "alias", fallback) ||
                          translateFromPresentation(x, "name", fallback)
                        : undefined) ||
                    translateFromPresentation(x, "alias", "en") ||
                    translateFromPresentation(x, "name", "en") ||
                    valueInAnyLanguage(x, ["alias", "name"]) ||
                    MISSING_ALIAS
                )
            }

            if (item == null) return MISSING_ALIAS

            if (isPlainObject(item)) {
                return withDisplaySuffix(t(item), item, i18n.language)
            }

            const s = String(item).trim()
            if (!s) return MISSING_ALIAS

            if (s.startsWith("{")) {
                try {
                    return t(JSON.parse(s))
                } catch {
                    return MISSING_ALIAS
                }
            }

            return MISSING_ALIAS
        },
        [i18n.language]
    )

    return aliasRenderer
}
