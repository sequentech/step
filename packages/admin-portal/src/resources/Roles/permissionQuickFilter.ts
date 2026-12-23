// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

interface PermissionSearchRow {
    name?: string | null
    displayName?: string | null
}

/** Match each grid quick-filter term against the canonical name or its translated label. */
export function permissionQuickFilter(value: unknown) {
    if (typeof value !== "string") return null
    const term = value.trim().toLowerCase()
    if (!term) return null

    return (_cellValue: unknown, row: PermissionSearchRow) =>
        row.name?.toLowerCase().includes(term) === true ||
        row.displayName?.toLowerCase().includes(term) === true
}
