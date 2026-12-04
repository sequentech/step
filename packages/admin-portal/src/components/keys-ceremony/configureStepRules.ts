// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Users restricted by election permission labels must pick one of their
 * elections: only unrestricted admins may create a Key Ceremony for all the
 * elections of the event. The backend enforces the same rule.
 */
export const canChooseAllElections = (permissionLabels: string[] | undefined | null): boolean =>
    !permissionLabels?.length

/**
 * Every trustee is selected by default, so that the ceremony can be created
 * even when the trustees picker is hidden by the tenant's custom CSS.
 * Trustees without a name cannot be chosen, and a name listed twice is one
 * choice of the picker, so it is selected once.
 */
export const defaultTrusteeNames = (
    trustees: Array<{name?: string | null}> | undefined | null
): string[] =>
    Array.from(
        new Set(
            (trustees ?? [])
                .map((trustee) => trustee.name)
                .filter((name): name is string => !!name)
        )
    ).sort((a, b) => a.localeCompare(b))

/**
 * Whether the selected trustees are fewer than the threshold requires. An
 * invalid threshold is reported by its own field, not here.
 */
export const needsMoreTrustees = (selected: unknown, threshold: unknown): boolean => {
    const required = Number(threshold)
    const count = Array.isArray(selected) ? selected.length : 0
    return Number.isInteger(required) && required >= 2 && count < required
}
