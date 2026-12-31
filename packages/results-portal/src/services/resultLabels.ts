// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {isTranslatablePresentation, translateFromPresentation} from "@sequentech/ui-core"
import {TFunction} from "i18next"
import {ResultsJson, ResultsRow, ResultsSerializedJson} from "@/types/results"

const isResultsJson = (value: unknown): value is ResultsJson => {
    if (
        value === null ||
        typeof value === "string" ||
        typeof value === "number" ||
        typeof value === "boolean"
    ) {
        return true
    }

    if (Array.isArray(value)) {
        return value.every(isResultsJson)
    }

    return typeof value === "object" && Object.values(value).every(isResultsJson)
}

export const parseMaybeJson = (
    value: ResultsSerializedJson | undefined
): ResultsSerializedJson | undefined => {
    if (typeof value !== "string") {
        return value
    }

    try {
        const parsed: unknown = JSON.parse(value)
        return isResultsJson(parsed) ? parsed : value
    } catch {
        return value
    }
}

export const translatedLabel = (
    row: ResultsRow | undefined,
    locale: string,
    fallback = "-",
    key: "name" | "description" = "name"
): string => {
    if (!row) {
        return fallback
    }

    const parsedPresentation = parseMaybeJson(row.presentation)
    const presentation = isTranslatablePresentation(parsedPresentation)
        ? parsedPresentation
        : undefined
    const translated = translateFromPresentation({...row, presentation}, key, locale)

    return typeof translated === "string" && translated.length ? translated : fallback
}

/** A type of contest is whatever the event calls it, which can also have its own text. */
export const contestTypeLabel = (type: string, t: TFunction): string =>
    t(`resultsPortal.areaLookup.contestType.${type}`, {defaultValue: type})

export const manifestTitle = (
    title: string | Record<string, string> | undefined,
    locale: string,
    fallback: string
) => {
    if (typeof title === "string") {
        return title
    }

    return title?.[locale] ?? title?.en ?? fallback
}
