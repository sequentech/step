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
            (trustees ?? []).map((trustee) => trustee.name).filter((name): name is string => !!name)
        )
    ).sort((a, b) => a.localeCompare(b))

/**
 * Whether the selected trustees are fewer than the threshold requires. An
 * invalid threshold is reported by its own field, not here.
 */
export const needsMoreTrustees = (selected: unknown, threshold: unknown): boolean => {
    const required = Number(threshold)
    const count = Array.isArray(selected) ? selected.length : 0
    return Number.isInteger(required) && required >= MIN_THRESHOLD && count < required
}

/** No Key Ceremony has a threshold, nor fewer distinct trustees, below this. */
export const MIN_THRESHOLD = 2

/**
 * The selected names the latest list of trustees no longer has. They must
 * never reach the backend, nor be silently replaced by other trustees: the
 * user removes them and chooses again.
 */
export const unavailableTrustees = (selected: unknown, available: string[]): string[] =>
    Array.isArray(selected) ? selected.filter((name) => !available.includes(name)) : []

/** The selected names that are trustees of the latest list, each once. */
export const availableSelectedTrustees = (selected: unknown, available: string[]): string[] =>
    Array.isArray(selected)
        ? Array.from(new Set(selected.filter((name) => available.includes(name))))
        : []

/**
 * What the user must do for the selection to be enough:
 * - `addTrustees`: the tenant has fewer distinct trustees than any ceremony
 *   needs, so trustees must be added or fixed; lowering the threshold can't help.
 * - `selectMore`: the threshold is already the minimum, so only selecting more
 *   trustees helps.
 * - `selectMoreOrLowerThreshold`: either helps.
 * Only trustees of the latest list count. An invalid threshold is reported by
 * its own field.
 */
export type TrusteeShortfall = "addTrustees" | "selectMore" | "selectMoreOrLowerThreshold" | null
export const trusteeShortfall = (
    selected: unknown,
    threshold: unknown,
    available: string[]
): TrusteeShortfall => {
    if (available.length < MIN_THRESHOLD) {
        return "addTrustees"
    }
    const valid = availableSelectedTrustees(selected, available)
    if (!needsMoreTrustees(valid, threshold)) {
        return null
    }
    return Number(threshold) > MIN_THRESHOLD ? "selectMoreOrLowerThreshold" : "selectMore"
}
