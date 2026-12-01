// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Which columns an election event's Voters tab shows before an operator picks
 * any (sequentech/meta#15530).
 *
 * React-admin's `DatagridConfigurable` hides a column by default when its
 * `source` is in `omit`, and only until the operator saves a selection: a saved
 * `columns` preference wins, so a returning operator keeps theirs. The column
 * chooser itself stays behind `ee-voters-columns`. Users and Roles has no
 * election event and keeps its own defaults.
 */

/** The source of a user-profile attribute's column. */
export const attributeSource = (name: string): string => `attributes['${name}']`

/** The source of the Elections column (`authorized-election-ids`). */
export const ELECTIONS_SOURCE = "attributes.authorized-election-ids"

/** Attributes shown by default on the Voters tab, unlike other attributes. */
export const VOTER_ATTRIBUTES_SHOWN_BY_DEFAULT: readonly string[] = ["middleName", "dateOfBirth"]

/** Columns hidden by default on the Voters tab. */
export const VOTER_COLUMNS_HIDDEN_BY_DEFAULT: readonly string[] = [
    "username",
    ELECTIONS_SOURCE,
    attributeSource("annotations"),
    attributeSource("termsOfService"),
    attributeSource("sequent.read-only.verified-channels"),
]

/**
 * The `omit` list for the users table.
 *
 * `base` is what the table hides everywhere; `attributeNames` are the profile
 * attributes rendered as generic columns, each hidden by default as before. On
 * an election event's Voters tab, middle name and date of birth are shown and
 * the Voters-specific columns above are hidden.
 */
export const omittedColumns = (
    base: readonly string[],
    attributeNames: readonly string[],
    onVotersTab: boolean
): string[] => {
    const attributes = attributeNames
        .filter((name) => !(onVotersTab && VOTER_ATTRIBUTES_SHOWN_BY_DEFAULT.includes(name)))
        .map(attributeSource)
    const omitted = [
        ...base,
        ...attributes,
        ...(onVotersTab ? VOTER_COLUMNS_HIDDEN_BY_DEFAULT : []),
    ]
    return [...new Set(omitted)]
}
