// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useContext, useMemo} from "react"
import {useDataProvider} from "react-admin"
import {useQuery} from "@tanstack/react-query"
import {Sequent_Backend_Election} from "@/gql/graphql"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {VoterFilter} from "./approvalReview"
import {
    ERegistryLookup,
    IRegistryScope,
    RegistryVoter,
    findRegistryVoters,
    matchedVoterLookups,
    registryScopes,
} from "./registryLookup"

/** Every election of an event, as the portal's other election lists read them. */
const ALL_ELECTIONS = 9999
/** How long a page's matched voters stay cached, so paging back doesn't look them up again. */
const MATCHED_VOTERS_STALE_MS = 5 * 60 * 1000

export interface IRegistryReach {
    /**
     * LOADING until the user's profile, and with it their permission labels, is known and the
     * event's elections load, FAILED if they can't be read, DONE after.
     */
    status: ERegistryLookup
    /** The get_users scopes of the voters of a Post (`registryScopes`). */
    scopesFor: (postLabel: string | null | undefined) => IRegistryScope[]
    find: (
        scopes: IRegistryScope[],
        filters: VoterFilter[],
        perPage: number
    ) => Promise<RegistryVoter[]>
}

/**
 * The registry voters the signed-in user may look up, by Post: a user with permission labels
 * reads the event's elections to scope each lookup to those of a Post their labels reach.
 */
export const useRegistryReach = (electionEventId: string): IRegistryReach => {
    const dataProvider = useDataProvider()
    const [tenantId] = useTenantStore()
    const {userId, permissionLabels} = useContext(AuthContext)
    // The permission labels arrive with the profile: until then every user looks unlabeled.
    const known = !!userId
    const limited = permissionLabels.length > 0
    const elections = useQuery({
        queryKey: ["registry-elections", tenantId, electionEventId],
        enabled: known && limited && !!electionEventId,
        queryFn: async () => {
            const {data} = await dataProvider.getList<Sequent_Backend_Election>(
                "sequent_backend_election",
                {
                    filter: {election_event_id: electionEventId},
                    pagination: {page: 1, perPage: ALL_ELECTIONS},
                    sort: {field: "id", order: "ASC"},
                }
            )
            return data
        },
    })
    const status = !known
        ? ERegistryLookup.LOADING
        : !limited
          ? ERegistryLookup.DONE
          : elections.isError
            ? ERegistryLookup.FAILED
            : elections.isSuccess
              ? ERegistryLookup.DONE
              : ERegistryLookup.LOADING
    return {
        status,
        scopesFor: (postLabel) => registryScopes(permissionLabels, postLabel, elections.data ?? []),
        find: (scopes, filters, perPage) =>
            findRegistryVoters(dataProvider, {tenantId, electionEventId, scopes, filters, perPage}),
    }
}

export interface IPostRegistry {
    /** DONE once the Post's voters can be looked up, OUT_OF_REACH if they never can. */
    status: ERegistryLookup
    scopes: IRegistryScope[]
    find: (filters: VoterFilter[], perPage: number) => Promise<RegistryVoter[]>
}

/** The registry voters of an enrollment's Post (`postLabel`), as the signed-in user may look them up. */
export const usePostRegistry = (
    electionEventId: string,
    postLabel: string | null | undefined
): IPostRegistry => {
    const reach = useRegistryReach(electionEventId)
    const scopes = reach.scopesFor(postLabel)
    return {
        status:
            reach.status === ERegistryLookup.DONE && scopes.length === 0
                ? ERegistryLookup.OUT_OF_REACH
                : reach.status,
        scopes,
        find: (filters, perPage) => reach.find(scopes, filters, perPage),
    }
}

/** The voters the applications were matched to, by id, looked up together (`matchedVoterLookups`). */
export const useMatchedVoters = (
    electionEventId: string,
    applications: Array<{applicant_id?: string | null; permission_label?: string | null}>
): ReadonlyMap<string, RegistryVoter> => {
    const reach = useRegistryReach(electionEventId)
    const lookups = matchedVoterLookups(applications, reach.scopesFor)
    const {data} = useQuery({
        queryKey: ["approval-matched-voters", electionEventId, lookups],
        enabled: reach.status === ERegistryLookup.DONE && lookups.length > 0,
        queryFn: async () => {
            const pages = await Promise.all(
                lookups.map(({scope, ids}) => reach.find([scope], [{user_ids: ids}], ids.length))
            )
            return pages.flat()
        },
        staleTime: MATCHED_VOTERS_STALE_MS,
    })
    return useMemo(() => new Map((data ?? []).map((voter) => [voter.id, voter])), [data])
}
