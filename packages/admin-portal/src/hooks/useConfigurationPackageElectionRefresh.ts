// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useCallback, useContext, useLayoutEffect, useRef} from "react"
import {useApolloClient} from "@apollo/client"
import {useQueryClient, type Query} from "@tanstack/react-query"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {FETCH_ELECTIONS_TREE} from "@/queries/GetElectionEventsTree"

const eventName = "sequent:configuration-package-election-imported"
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i

interface ImportScope {
    tenantId: string
    actor: string
    /** The events the verified receipt says were imported, companions included. */
    electionEventIds?: string[]
}

export function notifyConfigurationPackageElectionImported(scope: ImportScope): void {
    window.dispatchEvent(new CustomEvent<ImportScope>(eventName, {detail: scope}))
}

/**
 * Calls `onImported` for the current operator's own imports in the current
 * tenant, after a forced token refresh: the import may have written the
 * operator's `permission_labels` attribute, and Hasura filters elections by
 * the token's labels claim, so reads with the old token would miss them.
 */
function useConfigurationPackageImport(
    onImported: (scope: ImportScope) => Promise<unknown> | void
): void {
    const [tenantId] = useTenantStore()
    const {userId, updateTokenAndPermissionLabels} = useContext(AuthContext)
    // The provider recreates this function on every render; read the latest.
    const refreshToken = useRef(updateTokenAndPermissionLabels)
    refreshToken.current = updateTokenAndPermissionLabels
    useLayoutEffect(() => {
        if (!tenantId || !userId) return
        const listener = (event: Event) => {
            const scope = (event as CustomEvent<ImportScope>).detail
            if (scope?.tenantId === tenantId && scope.actor === userId) {
                void Promise.resolve(refreshToken.current?.())
                    .catch(() => undefined)
                    .then(() => onImported(scope))
                    .catch(() => undefined)
            }
        }
        window.addEventListener(eventName, listener)
        return () => window.removeEventListener(eventName, listener)
    }, [tenantId, userId, onImported])
}

/** Only the current operator's election queries should refresh. */
export function useConfigurationPackageElectionRefresh(
    refetch: () => Promise<unknown> | void
): void {
    const onImported = useCallback(() => refetch(), [refetch])
    useConfigurationPackageImport(onImported)
}

/**
 * The receipt's event ids, distinct and well formed. An older receipt names
 * none, so it refreshes only the event list: no tree is guessed from the
 * selection and no query is widened to find the imported events.
 */
const importedEventIds = (scope: ImportScope): string[] =>
    Array.from(
        new Set(
            (Array.isArray(scope.electionEventIds) ? scope.electionEventIds : []).filter(
                (id): id is string => typeof id === "string" && uuid.test(id)
            )
        )
    )

/** react-admin's getList of one of these events' elections, as the event page reads it. */
const isElectionListOf =
    (eventIds: string[]) =>
    ({queryKey}: Query): boolean => {
        const [resource, method, params] = queryKey as [unknown, unknown, any]
        return (
            resource === "sequent_backend_election" &&
            method === "getList" &&
            eventIds.includes(params?.filter?.election_event_id)
        )
    }

/**
 * After a verified import, the event list plus the elections of exactly the
 * events the receipt names, primary and companion alike, whether or not one is
 * open now: the menu's elections tree is read again into the cache, and the
 * event page's election lists are invalidated. An older receipt without ids
 * refreshes only the list, never whatever happens to be selected. Every read
 * keeps the operator's own rights.
 */
export function useConfigurationPackageElectionTreeRefresh(
    refetchEvents: () => Promise<unknown> | void
): void {
    const client = useApolloClient()
    const queryClient = useQueryClient()
    const onImported = useCallback(
        (scope: ImportScope) => {
            const eventIds = importedEventIds(scope)
            const trees = eventIds.map((electionEventId) =>
                client
                    .query({
                        query: FETCH_ELECTIONS_TREE,
                        variables: {tenantId: scope.tenantId, electionEventId},
                        fetchPolicy: "network-only",
                    })
                    .catch(() => undefined)
            )
            const lists = eventIds.length
                ? queryClient
                      .invalidateQueries({predicate: isElectionListOf(eventIds)})
                      .catch(() => undefined)
                : undefined
            return Promise.all([refetchEvents(), ...trees, lists])
        },
        [client, queryClient, refetchEvents]
    )
    useConfigurationPackageImport(onImported)
}
