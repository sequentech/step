// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {UserProfileAttribute} from "@/gql/graphql"

export const ID_CARD_NUMBER_ATTR_NAME = "sequent.read-only.id-card-number"
export const ID_CARD_TYPE_ATTR_NAME = "sequent.read-only.id-card-type"

/**
 * The voter's identity document. Enrollment captures it, and the
 * id-card-number-validated attribute records its verification, so an admin
 * editing other fields of an existing voter is never made to enter it.
 */
const IDENTITY_DOCUMENT_ATTRIBUTES: ReadonlySet<string> = new Set([
    ID_CARD_NUMBER_ATTR_NAME,
    ID_CARD_TYPE_ATTR_NAME,
])

export const isIdentityDocumentAttribute = (name?: string | null): boolean =>
    Boolean(name && IDENTITY_DOCUMENT_ATTRIBUTES.has(name))

/** Keycloak controls requiredness. Username remains required by Step, while
 * email keeps its existing optional behavior. */
export const isProfileRequired = (attribute: UserProfileAttribute): boolean =>
    Boolean(
        (attribute?.required?.roles || attribute?.name === "username") &&
            attribute?.name !== "email"
    )

export const hasStoredValue = (value: unknown): boolean => {
    if (Array.isArray(value)) {
        return value.some((item) => typeof item === "string" && item.trim() !== "")
    }
    return typeof value === "string" && value.trim() !== ""
}

/**
 * Whether the form insists on a value for the attribute.
 *
 * A new voter is held to the profile as is. An existing voter keeps the
 * identity document it has: one that is stored cannot be cleared, but one that
 * was never stored is not demanded by an edit to unrelated fields. A value the
 * admin does enter is still checked like any other.
 */
export const isRequiredOnVoterForm = (
    attribute: UserProfileAttribute,
    {createMode, storedValue}: {createMode: boolean; storedValue: unknown}
): boolean => {
    if (!isProfileRequired(attribute)) {
        return false
    }
    if (createMode || !isIdentityDocumentAttribute(attribute.name)) {
        return true
    }
    return hasStoredValue(storedValue)
}
