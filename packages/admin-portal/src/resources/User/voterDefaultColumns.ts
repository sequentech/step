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
    /** Attributes hidden by default by this profile (their columns get a source). */
    hiddenAttributes: readonly string[]
    /** Column sources hidden by default: the attributes above and fixed columns. */
    hidden: readonly string[]
}

/** The source of a user-profile attribute's column. */
export const attributeSource = (name: string): string => `attributes['${name}']`

/** The source of the Elections column (`authorized-election-ids`). */
export const ELECTIONS_SOURCE = "attributes.authorized-election-ids"

const COMELEC_HIDDEN_ATTRIBUTES = [
    "annotations",
    "termsOfService",
    "sequent.read-only.verified-channels",
]

export const COMELEC_VOTER_COLUMNS: VoterColumnProfile = {
    id: "comelec",
    version: "meta-15530-v1",
    shownAttributes: ["middleName", "dateOfBirth"],
    hiddenAttributes: COMELEC_HIDDEN_ATTRIBUTES,
    hidden: ["username", ELECTIONS_SOURCE, ...COMELEC_HIDDEN_ATTRIBUTES.map(attributeSource)],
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
 * The user-profile attribute annotation that marks an attribute's column as
 * shown by default on an election event's Voters tab (sequentech/meta#15619),
 * e.g. `"annotations": {"voterListColumn": "default"}`. Set in the realm (its
 * import or Keycloak's Realm settings → User profile → attribute →
 * Annotations), so each deployment picks its own defaults.
 */
export const VOTER_LIST_COLUMN_ANNOTATION = "voterListColumn"
export const VOTER_LIST_COLUMN_DEFAULT = "default"

/** Shown by default whenever the realm annotates any attribute. */
export const ID_VALIDATED_ATTRIBUTE = "sequent.read-only.id-card-number-validated"

/** User-profile attributes the table shows as built-in columns (not `attributes[...]`). */
const BASIC_INFO_SOURCES = ["first_name", "last_name", "email", "username"]

/**
 * Columns with their own source, hidden by default under realm annotations
 * unless an annotation names them: Elections, Datafix's voted channel and
 * disable comment, and support materials viewed.
 */
const REALM_HIDDEN_COLUMNS = [
    ELECTIONS_SOURCE,
    attributeSource("voted-channel"),
    attributeSource("disable-comment"),
    attributeSource("support-materials-acknowledged"),
]

interface ProfileAttribute {
    name?: string | null
    annotations?: unknown
}

/** Whether a user-profile attribute carries `voterListColumn: default`. */
export const isDefaultVoterListColumn = (attribute: ProfileAttribute): boolean => {
    const annotations = attribute.annotations as Record<string, unknown> | null | undefined
    const value = annotations?.[VOTER_LIST_COLUMN_ANNOTATION]
    return typeof value === "string" && value.trim().toLowerCase() === VOTER_LIST_COLUMN_DEFAULT
}

/** A short, stable hash, so the grid key changes when the annotated set does. */
const shortHash = (text: string): string => {
    let hash = 5381
    for (let i = 0; i < text.length; i++) {
        hash = ((hash << 5) + hash + text.charCodeAt(i)) | 0
    }
    return (hash >>> 0).toString(36)
}

/**
 * The Voters tab's profile from the realm's user profile: when any attribute
 * carries `voterListColumn: default`, the default columns are those attributes
 * plus the fixed ones (Enabled, Username, Area, ID validated?, Voted, Actions);
 * every other column stays available through Columns. Without any annotation
 * (or outside an election event) there is none, and the table keeps its
 * previous defaults (or the `VOTER_COLUMNS_PROFILE` setting's).
 */
export const realmVoterColumns = (
    attributes: readonly ProfileAttribute[] | null | undefined,
    onVotersTab: boolean
): VoterColumnProfile | undefined => {
    if (!onVotersTab || !attributes) {
        return undefined
    }
    const names = attributes
        .map((attribute) => attribute.name)
        .filter((name): name is string => Boolean(name))
    const annotated = attributes
        .filter(isDefaultVoterListColumn)
        .map((attribute) => attribute.name)
        .filter((name): name is string => Boolean(name))
    if (annotated.length === 0) {
        return undefined
    }
    const shown = Array.from(new Set([...annotated, ID_VALIDATED_ATTRIBUTE, "username"]))
    const hiddenAttributes = names.filter(
        (name) => !shown.includes(name) && !BASIC_INFO_SOURCES.includes(name)
    )
    const hiddenBasic = BASIC_INFO_SOURCES.filter((name) => !shown.includes(name))
    const hidden = [
        ...hiddenBasic,
        ...REALM_HIDDEN_COLUMNS.filter(
            (source) =>
                !shown.some(
                    (name) =>
                        attributeSource(name) === source ||
                        (name === "authorized-election-ids" && source === ELECTIONS_SOURCE)
                )
        ),
        ...hiddenAttributes.map(attributeSource),
    ]
    return {
        id: "realm",
        version: `realm-${shortHash([...annotated].sort().join("\n"))}`,
        shownAttributes: shown,
        hiddenAttributes,
        hidden: Array.from(new Set(hidden)),
    }
}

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
    return Array.from(new Set([...base, ...attributes, ...(profile?.hidden ?? [])]))
}

/**
 * The `source` of a multivalued attribute's column: set only for the attributes
 * the profile names, so `omit` can hide (or keep showing) exactly those. Every
 * other multivalued column keeps no source, as before, so it shows as it did,
 * in Users and Roles, other deployments and a customized COMELEC realm alike.
 */
export const multivaluedSource = (
    name: string | null | undefined,
    profile?: VoterColumnProfile
): string | undefined =>
    profile &&
    name &&
    (profile.hiddenAttributes.includes(name) || profile.shownAttributes.includes(name))
        ? attributeSource(name)
        : undefined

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
 * Idempotent; ListUsers calls it from a layout effect, before the grid mounts.
 * Returns whether it ran.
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
