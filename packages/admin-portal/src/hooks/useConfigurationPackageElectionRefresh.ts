// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useCallback, useContext, useLayoutEffect, useRef} from "react"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"

const eventName = "sequent:configuration-package-election-imported"

interface ImportScope {
    tenantId: string
    actor: string
}

export function notifyConfigurationPackageElectionImported(scope: ImportScope): void {
    window.dispatchEvent(new CustomEvent<ImportScope>(eventName, {detail: scope}))
}

/** Only the current operator's election queries should refresh. */
export function useConfigurationPackageElectionRefresh(
    refetch: () => Promise<unknown> | void
): void {
    const [tenantId] = useTenantStore()
    const {userId} = useContext(AuthContext)
    useLayoutEffect(() => {
        if (!tenantId || !userId) return
        const onImported = (event: Event) => {
            const scope = (event as CustomEvent<ImportScope>).detail
            if (scope?.tenantId === tenantId && scope.actor === userId) {
                void refetch()?.catch(() => undefined)
            }
        }
        window.addEventListener(eventName, onImported)
        return () => window.removeEventListener(eventName, onImported)
    }, [tenantId, userId, refetch])
}

/**
 * After a verified import, the event list and the elections tree of the event
 * expanded when Apply completes: the tree is a separate cached read, so
 * refreshing the list alone left new elections hidden until a reload. Each is
 * read again with the operator's own rights; nothing is widened.
 */
export function useConfigurationPackageElectionTreeRefresh(
    refetchEvents: () => Promise<unknown> | void,
    expandedEventId: string | null | undefined,
    refetchElections: (electionEventId: string) => Promise<unknown> | void
): void {
    // The event expanded at completion, which may differ from the one at Apply.
    const expanded = useRef(expandedEventId)
    expanded.current = expandedEventId
    const refresh = useCallback(() => {
        const eventId = expanded.current
        // A tree read that throws, even synchronously, must not cost the list its refresh.
        const elections = eventId
            ? Promise.resolve()
                  .then(() => refetchElections(eventId))
                  .catch(() => undefined)
            : undefined
        return Promise.all([refetchEvents(), elections])
    }, [refetchEvents, refetchElections])
    useConfigurationPackageElectionRefresh(refresh)
}
