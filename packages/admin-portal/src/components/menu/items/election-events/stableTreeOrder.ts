// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** The fields the sidebar tree orders its election events and elections by. */
export type StableTreeOrderItem = {
    id: string
    name?: string | null
    created_at?: string | null
}

const createdAtMs = (value?: string | null): number => {
    const ms = value ? Date.parse(value) : NaN
    // Rows without a creation date go last rather than jumping around.
    return Number.isNaN(ms) ? Number.POSITIVE_INFINITY : ms
}

/**
 * Orders the sidebar tree's election events or elections by creation date
 * (oldest first), then name, then id. The result depends only on these
 * fields, never on the order rows came back in, so refetches, polling and
 * Apollo cache merges cannot reorder the list.
 */
export const compareStableTreeOrder = (a: StableTreeOrderItem, b: StableTreeOrderItem): number => {
    const byCreatedAt = createdAtMs(a.created_at) - createdAtMs(b.created_at)
    if (byCreatedAt !== 0 && !Number.isNaN(byCreatedAt)) {
        return byCreatedAt < 0 ? -1 : 1
    }
    const nameA = a.name ?? ""
    const nameB = b.name ?? ""
    if (nameA !== nameB) {
        return nameA < nameB ? -1 : 1
    }
    if (a.id === b.id) {
        return 0
    }
    return a.id < b.id ? -1 : 1
}

/** Returns a sorted copy; the input array is left untouched. */
export const sortStableTreeOrder = <T extends StableTreeOrderItem>(items: ReadonlyArray<T>): T[] =>
    [...items].sort(compareStableTreeOrder)
