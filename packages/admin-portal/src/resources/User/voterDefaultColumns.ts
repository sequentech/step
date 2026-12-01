// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {Store} from "react-admin"

/**
 * Which columns an election event's Voters tab shows before an operator picks
 * any, for a deployment that asks for a profile (sequentech/meta#15530).
 *
 * **Opt-in.** Nothing changes unless `VOTER_COLUMNS_PROFILE` in
 * `global-settings.json` names a known profile (the nginx entrypoint lets the
 * container's environment set it). Every other deployment, and Users and Roles
 * everywhere (no election event), keeps the table's own defaults.
 *
 * React-admin's `DatagridConfigurable` hides a column by default when its
 * `source` is in `omit`. A saved `columns` preference (an operator's own
 * selection) always wins and is never touched here.
 */

/** The `global-settings.json` key that selects a profile. */
export const VOTER_COLUMNS_SETTING = "VOTER_COLUMNS_PROFILE"

export interface VoterColumnProfile {
    /** The value of `VOTER_COLUMNS_PROFILE` that selects it. */
    id: string
    /** Stored once a Voters grid's defaults were migrated to this profile. */
    version: string
    /** Attributes shown by default, unlike other attributes. */
    shownAttributes: readonly string[]
    /** Column sources hidden by default. */
    hidden: readonly string[]
}

/** The source of a user-profile attribute's column. */
export const attributeSource = (name: string): string => `attributes['${name}']`

/** The source of the Elections column (`authorized-election-ids`). */
export const ELECTIONS_SOURCE = "attributes.authorized-election-ids"

export const COMELEC_VOTER_COLUMNS: VoterColumnProfile = {
    id: "comelec",
    version: "meta-15530-v1",
    shownAttributes: ["middleName", "dateOfBirth"],
    hidden: [
        "username",
        ELECTIONS_SOURCE,
        attributeSource("annotations"),
        attributeSource("termsOfService"),
        attributeSource("sequent.read-only.verified-channels"),
    ],
}

const PROFILES: readonly VoterColumnProfile[] = [COMELEC_VOTER_COLUMNS]

/**
 * The profile for this table: only on an election event's Voters tab, and only
 * when the setting names a known profile exactly.
 */
export const voterColumnProfile = (
    setting: unknown,
    onVotersTab: boolean
): VoterColumnProfile | undefined =>
    onVotersTab && typeof setting === "string"
        ? PROFILES.find((profile) => profile.id === setting.trim())
        : undefined

/**
 * The `omit` list for the users table. Without a profile it is exactly what the
 * table always hid: `base` and every generic attribute column.
 */
export const omittedColumns = (
    base: readonly string[],
    attributeNames: readonly string[],
    profile?: VoterColumnProfile
): string[] => {
    const attributes = attributeNames
        .filter((name) => !profile?.shownAttributes.includes(name))
        .map(attributeSource)
    return [...new Set([...base, ...attributes, ...(profile?.hidden ?? [])])]
}

/**
 * The `source` of a multivalued attribute's column: set only under a profile,
 * so `omit` can hide it there. Without one the column keeps no source, as before,
 * so Users and Roles and other deployments render it exactly as they did.
 */
export const multivaluedSource = (
    name: string | null | undefined,
    profile?: VoterColumnProfile
): string | undefined => (profile && name ? attributeSource(name) : undefined)

/** The store keys `DatagridConfigurable` keeps for a grid. */
export const gridKeys = (preferenceKey: string) => ({
    availableColumns: `preferences.${preferenceKey}.availableColumns`,
    omit: `preferences.${preferenceKey}.omit`,
    columns: `preferences.${preferenceKey}.columns`,
    version: `preferences.${preferenceKey}.defaultColumnsVersion`,
})

/**
 * The Voters grid's preference key under a profile: its own, per profile version.
 *
 * The pinned `DatagridConfigurable` rewrites its stored `availableColumns` and
 * `omit` only when the number of columns changes, and a profile does not change
 * it, so under the old key an operator who opened the tab before would keep the
 * old defaults. Under a fresh key it stores them from the profile's `omit`.
 * Without a profile the key is the table's own, as before.
 */
export const voterGridKey = (preferenceKey: string, profile?: VoterColumnProfile): string =>
    profile ? `${preferenceKey}_${profile.version.replaceAll("-", "_")}` : preferenceKey

/**
 * Carry an operator's own column selection over to the profile's grid key, once.
 *
 * Only the Voters grid's explicit `columns` (child indices, in the operator's
 * order) is copied, as it is; the grid's children and their order are the same
 * under both keys, so the indices still name the same columns. Its stored
 * metadata and old defaults (`availableColumns`, `omit`) stay behind, so the
 * profile's defaults apply to everyone who never chose. Nothing is removed.
 * Safe to call while rendering and more than once. Returns whether it ran.
 */
export const carryVoterColumnSelection = (
    store: Pick<Store, "getItem" | "setItem">,
    preferenceKey: string,
    profile?: VoterColumnProfile
): boolean => {
    if (!profile) {
        return false
    }
    const from = gridKeys(preferenceKey)
    const to = gridKeys(voterGridKey(preferenceKey, profile))
    if (store.getItem(to.version) === profile.version) {
        return false
    }
    const explicit: unknown = store.getItem(from.columns)
    if (Array.isArray(explicit) && store.getItem(to.columns) === undefined) {
        store.setItem(to.columns, [...explicit])
    }
    store.setItem(to.version, profile.version)
    return true
}
