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
 * A record's display name with the suffix its labels carry: the ERT event's
 * "ERT", written at import from its signed companion declaration. Read from
 * `labels.display_name_suffix` only, never guessed from a name.
 */
export const withDisplaySuffix = (name: string, item: Record<string, unknown>): string => {
    const labels = item.labels
    const suffix = isPlainObject(labels) ? labels.display_name_suffix : undefined
    return typeof suffix === "string" && suffix.trim() !== "" && name !== MISSING_ALIAS
        ? `${name} ${suffix.trim()}`
        : name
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
                return withDisplaySuffix(t(item), item)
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
