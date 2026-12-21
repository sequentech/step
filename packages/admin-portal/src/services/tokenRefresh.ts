// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type Keycloak from "keycloak-js"

type RefreshableKeycloak = Pick<
    Keycloak,
    "updateToken" | "token" | "tokenParsed" | "refreshTokenParsed"
>

/** The labels of a Hasura claim such as `{"a","b"}`. */
export const parsePermissionLabels = (input: unknown): string[] =>
    typeof input === "string" ? Array.from(input.matchAll(/"(.*?)"/g), (match) => match[1]) : []

/**
 * Refresh the token now and return its permission labels.
 *
 * keycloak-js's `updateToken(minValidity)` refreshes only a token expiring
 * within `minValidity` seconds; `-1` always refreshes. Keycloak's mappers run
 * on every issued token, so the new token carries the user's current
 * attributes and roles, such as the `permission_labels` attribute a
 * configuration-package import has just written.
 */
export const forceTokenRefresh = async (keycloak: RefreshableKeycloak): Promise<string[]> => {
    await keycloak.updateToken(-1)
    if (keycloak.token) {
        const nowInSeconds = Math.floor(Date.now() / 1000)
        localStorage.setItem(
            "token",
            [keycloak.token, keycloak.refreshTokenParsed?.exp ?? nowInSeconds].join(":")
        )
    }
    return parsePermissionLabels(
        keycloak.tokenParsed?.["https://hasura.io/jwt/claims"]?.["x-hasura-permission-labels"]
    )
}
