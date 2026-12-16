// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const LIST_USERS = gql`
    query getUsers(
        $tenant_id: uuid!
        $election_event_id: uuid
        $election_id: uuid
        $email: jsonb
        $username: jsonb
        $first_name: jsonb
        $last_name: jsonb
        $limit: Int
        $offset: Int
        $userIds: [String!]
        $showVotesInfo: Boolean
        $attributes: jsonb
        $enabled: Boolean
        $email_verified: Boolean
        $sort: jsonb
        $has_voted: Boolean
        $authorized_to_election_alias: String
    ) {
        get_users(
            body: {
                tenant_id: $tenant_id
                election_event_id: $election_event_id
                election_id: $election_id
                email: $email
                username: $username
                first_name: $first_name
                last_name: $last_name
                limit: $limit
                offset: $offset
                user_ids: $userIds
                show_votes_info: $showVotesInfo
                attributes: $attributes
                enabled: $enabled
                email_verified: $email_verified
                sort: $sort
                has_voted: $has_voted
                authorized_to_election_alias: $authorized_to_election_alias
            }
        ) {
            items {
                id
                attributes
                email
                email_verified
                enabled
                first_name
                groups
                last_name
                username
                area {
                    id
                    name
                }
                votes_info {
                    election_id
                    num_votes
                }
            }
            total {
                aggregate {
                    count
                }
            }
        }
    }
`

/* take attributes obj when key is attribute field.
if for example, originally the field looks like sequent.read-only.mobile-number,
we will receive it as sequent%read-only%mobile-number
*/
export const formatUserAtributesToJsonb = (attributes: any) => {
    const newUserAttributesObject: Record<string, any> = {}
    if (attributes) {
        Object.entries(attributes).forEach(([key, value]) => {
            const convertedKey = key.replaceAll("%", ".")
            newUserAttributesObject[`'${convertedKey}'`] = value
        })
        return newUserAttributesObject
    }
    return null
}

export const formatUserSortToJsonb = (sort: Record<string, string>) => {
    const bracketAttribute = sort.field.match(/^attributes\[['"](.+)['"]\]$/)
    const dotAttribute = sort.field.match(/^attributes\.(.+)$/)
    const field = bracketAttribute?.[1] ?? dotAttribute?.[1] ?? sort.field

    return {
        "'field'": field,
        "'order'": sort.order,
    }
}

/**
 * The filter half of the get-users payload.
 *
 * Exported so the bulk delete can send byte-identical filters. Anything the
 * list applies but the delete omits would make the server resolve MORE voters
 * than the operator is looking at, and the delete is not reversible, so these
 * must not be maintained as two hand-copied lists.
 *
 * `filter` must be the merged filter the dataProvider receives -- user filters
 * plus the List's permanent `filter` prop -- not `filterValues` alone.
 */
export const buildUserFilterPayload = (filter: Record<string, any>) => ({
    email: filter.email || null,
    username: filter.username || null,
    first_name: filter.first_name || null,
    last_name: filter.last_name || null,
    attributes: filter.attributes ? formatUserAtributesToJsonb(filter.attributes) : null,
    enabled: filter.enabled ?? null,
    email_verified: filter.email_verified ?? null,
    has_voted: filter.has_voted ?? null,
    authorized_to_election_alias: filter.authorized_to_election_alias || null,
})

export const customBuildGetUsersVariables =
    (introspectionResults: any) =>
    (resource: any, raFetchType: any, params: any, nullParam: any) => {
        const {filter, pagination, sort} = params
        return {
            tenant_id: filter.tenant_id || null,
            election_event_id: filter.election_event_id || null,
            election_id: filter.election_id || null,
            email: filter.email || null,
            username: filter.username || null,
            first_name: filter.first_name || null,
            last_name: filter.last_name || null,
            limit: pagination?.perPage ? pagination?.perPage : null,
            offset:
                pagination?.page && pagination?.perPage
                    ? (pagination.page - 1) * pagination.perPage
                    : null,
            userIds: filter.user_ids || null,
            showVotesInfo: filter.election_event_id ? true : false,
            attributes: filter.attributes ? formatUserAtributesToJsonb(filter.attributes) : null,
            enabled: filter.enabled ?? null,
            email_verified: filter.email_verified ?? null,
            sort: sort ? formatUserSortToJsonb(sort) : null,
            has_voted: filter.has_voted ?? null,
            authorized_to_election_alias: filter.authorized_to_election_alias || null,
        }
    }
