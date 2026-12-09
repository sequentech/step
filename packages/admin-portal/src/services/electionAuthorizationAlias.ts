// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The value voters carry in Keycloak's `authorized-election-ids` attribute for
 * an election: its external_id, or its id when the external_id is blank. Never
 * the translated display alias. Matches the backend
 * (tally_boards.rs election_voter_authorization_aliases, participation report).
 */
export const electionAuthorizationAlias = (
    election: {id?: string | null; external_id?: string | null} | null | undefined
): string | undefined => election?.external_id?.trim() || election?.id || undefined
