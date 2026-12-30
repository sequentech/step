// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {toBCP47} from "@sequentech/ui-core"

/** An area in a published list: its id, the position of the one that contains it and its label. */
export type AreaRow = [id: string, container: number | null, label: string]

export interface AreaOption {
    id: string
    label: string
}

export interface Area extends AreaOption {
    position: number
    container?: Area
    inside: Area[]
    words: string[]
}

const MAX_MATCHES = 20
const WORD_SEPARATORS = new RegExp("[^\\p{L}\\p{N}]+", "u")

// Case, accents and leading zeros make no difference: "0387" finds "Área 387".
const searchWords = (text: string): string[] =>
    text
        .normalize("NFD")
        .replace(/[\u0300-\u036f]/g, "")
        .toLowerCase()
        .split(WORD_SEPARATORS)
        .filter((word) => word.length > 0)
        .map((word) => word.replace(/^0+(?=\d)/, ""))

/** The areas of a published list, in which each one comes after the one that contains it. */
export const readAreas = (rows: AreaRow[]): Area[] => {
    const areas: Area[] = []
    rows.forEach(([id, containerPosition, label], position) => {
        const container = containerPosition === null ? undefined : areas[containerPosition]
        const area: Area = {id, label, position, container, inside: [], words: searchWords(label)}
        container?.inside.push(area)
        areas.push(area)
    })
    return areas
}

/** The areas by name, in which "Area 2" comes before "Area 10". */
export const sortAreas = <T extends AreaOption>(areas: T[], locale: string): T[] => {
    const {compare} = new Intl.Collator(toBCP47(locale), {numeric: true})
    return [...areas].sort((left, right) => compare(left.label, right.label))
}

/** The area and those that contain it, from the largest one. */
export const areaPath = (area: Area | undefined): Area[] =>
    area ? [...areaPath(area.container), area] : []

/** The area and all those inside it, at any level. */
export const areaContent = (area: Area): Area[] => [area, ...area.inside.flatMap(areaContent)]

export const pathLabel = (area: Area | undefined): string =>
    areaPath(area)
        .map(({label}) => label)
        .join(" › ")

/**
 * The areas that have every word of `query`, or the start of it, in their label
 * or in those of the areas that contain them. At least one has to be in their own.
 * Those that match equally well keep the order of `areas`.
 */
export const searchAreas = (areas: Area[], query: string): Area[] => {
    const wanted = searchWords(query)
    const matches = areas.flatMap((area) => {
        const own = wanted.filter((word) => area.words.some((label) => label.startsWith(word)))
        if (wanted.length > 0 && own.length === 0) return []

        const path = areaPath(area)
        const isMatch = wanted.every((word) =>
            path.some(({words}) => words.some((label) => label.startsWith(word)))
        )
        const exactWords = own.filter((word) => area.words.includes(word)).length
        return isMatch ? [{area, exactWords, depth: path.length}] : []
    })

    return matches
        .sort((left, right) => right.exactWords - left.exactWords || left.depth - right.depth)
        .slice(0, MAX_MATCHES)
        .map(({area}) => area)
}
