// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {DataProvider} from "react-admin"
import {electionAuthorizationAlias} from "@/services/electionAuthorizationAlias"
import {IRegistryVoter, VoterFilter, matchedVoterId} from "./approvalReview"

/** Where a registry lookup stands, as the review shows it. */
export enum ERegistryLookup {
    LOADING = "LOADING",
    /** Looked up: the voters found, if any. */
    DONE = "DONE",
    /** The reviewer's permission labels reach no election of the enrollment's Post. */
    OUT_OF_REACH = "OUT_OF_REACH",
    FAILED = "FAILED",
}

/**
 * What one get_users call adds to its filter: nothing for the voters of the whole event, or
 * an election and the alias its voters carry. A user with permission labels is answered only
 * the latter, for an election their labels reach (sequentech/meta#15728).
 */
export interface IRegistryScope {
    election_id?: string
    authorized_to_election_alias?: string
}

/** The voters of the whole event, which a user without permission labels looks up. */
export const EVENT_SCOPE: IRegistryScope = {}

export interface IScopedElection {
    id: string
    external_id?: string | null
    permission_label?: string | null
}

/** A registry voter as get_users lists it. */
export type RegistryVoter = IRegistryVoter & {id: string}

/**
 * The get_users scopes of the voters of the Post with `postLabel`: the whole event for a user
 * without permission labels, otherwise each election of that Post their labels reach, as the
 * Voters tab lists them. An election without a label is reached by everyone.
 */
export const registryScopes = (
    permissionLabels: string[],
    postLabel: string | null | undefined,
    elections: IScopedElection[]
): IRegistryScope[] => {
    if (permissionLabels.length === 0) {
        return [EVENT_SCOPE]
    }
    const post = postLabel || null
    if (post && !permissionLabels.includes(post)) {
        return []
    }
    return elections
        .filter((election) => (election.permission_label || null) === post)
        .flatMap((election) => {
            const alias = electionAuthorizationAlias(election)
            return alias ? [{election_id: election.id, authorized_to_election_alias: alias}] : []
        })
}

/** Each voter once, in the order found. */
export const uniqueVoters = <T extends IRegistryVoter>(voters: T[]): T[] => {
    const seen = new Set<string>()
    return voters.filter((voter) => {
        const id = voter.id ?? ""
        if (!id || seen.has(id)) {
            return false
        }
        seen.add(id)
        return true
    })
}

export interface IRegistryQuery {
    tenantId: string | null
    electionEventId: string
    scopes: IRegistryScope[]
    filters: VoterFilter[]
    /** The most voters each get_users call returns. */
    perPage: number
}

const byId = (left: RegistryVoter, right: RegistryVoter) =>
    left.id < right.id ? -1 : left.id > right.id ? 1 : 0

/**
 * The voters any of the filters finds in any of the scopes: one get_users call for each pair.
 * Each filter keeps the first `perPage` voters by id of all its scopes, as one call would.
 */
export const findRegistryVoters = async (
    dataProvider: DataProvider,
    {tenantId, electionEventId, scopes, filters, perPage}: IRegistryQuery
): Promise<RegistryVoter[]> => {
    const found = await Promise.all(
        filters.map(async (filter) => {
            const pages = await Promise.all(
                scopes.map((scope) =>
                    dataProvider.getList<RegistryVoter>("user", {
                        filter: {
                            tenant_id: tenantId,
                            election_event_id: electionEventId,
                            ...filter,
                            ...scope,
                        },
                        pagination: {page: 1, perPage},
                        sort: {field: "id", order: "ASC"},
                    })
                )
            )
            const voters = uniqueVoters(pages.flatMap((page) => page.data))
            return scopes.length > 1 ? voters.sort(byId).slice(0, perPage) : voters
        })
    )
    return uniqueVoters(found.flat())
}

/** One get_users call of `matchedVoterLookups`: the voters with `ids` in `scope`. */
export interface IMatchedVoterLookup {
    scope: IRegistryScope
    ids: string[]
}

/**
 * The get_users calls that find the voters the applications were matched to: one per scope
 * of their Posts, with every voter the scope covers, rather than one per application.
 */
export const matchedVoterLookups = (
    applications: Array<{applicant_id?: string | null; permission_label?: string | null}>,
    scopesFor: (postLabel: string | null | undefined) => IRegistryScope[]
): IMatchedVoterLookup[] => {
    const lookups = new Map<string, IMatchedVoterLookup>()
    applications.forEach((application) => {
        const id = matchedVoterId(application)
        if (!id) {
            return
        }
        scopesFor(application.permission_label).forEach((scope) => {
            const key = JSON.stringify(scope)
            const lookup = lookups.get(key) ?? {scope, ids: []}
            if (!lookup.ids.includes(id)) {
                lookup.ids.push(id)
            }
            lookups.set(key, lookup)
        })
    })
    return Array.from(lookups.values())
}

/** Where a lookup stands: the registry's while it can't be searched, then the query's. */
export const lookupStatus = (
    registry: ERegistryLookup,
    query: {isError: boolean; isLoading: boolean}
): ERegistryLookup =>
    registry !== ERegistryLookup.DONE
        ? registry
        : query.isError
          ? ERegistryLookup.FAILED
          : query.isLoading
            ? ERegistryLookup.LOADING
            : ERegistryLookup.DONE
