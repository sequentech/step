// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useCallback, useEffect, useState} from "react"

/**
 * Requests someone hid from their own "Waiting for my signature" list. It is
 * only their view, kept in this browser under their user id: the request,
 * its signatures and everyone else's list stay as they are.
 */
export const dismissedKey = (userId: string) => `signing.waiting.dismissed.${userId}`

export const readDismissed = (userId: string | undefined): string[] => {
    if (!userId) return []
    try {
        const ids = JSON.parse(localStorage.getItem(dismissedKey(userId)) ?? "[]")
        return Array.isArray(ids) ? ids.filter((id) => typeof id === "string") : []
    } catch {
        return []
    }
}

const writeDismissed = (userId: string, ids: string[]) => {
    try {
        localStorage.setItem(dismissedKey(userId), JSON.stringify(ids))
    } catch {
        // Without storage the dismissal lasts until the page reloads.
    }
}

export const useDismissedRequests = (userId: string | undefined) => {
    const [ids, setIds] = useState<string[]>(() => readDismissed(userId))
    // Someone else signing in on this browser sees only their own dismissals.
    useEffect(() => setIds(readDismissed(userId)), [userId])
    const change = useCallback(
        (next: (current: string[]) => string[]) => {
            setIds((current) => {
                const updated = next(current)
                if (userId) writeDismissed(userId, updated)
                return updated
            })
        },
        [userId]
    )
    return {
        isDismissed: (requestId: string) => ids.includes(requestId),
        dismiss: (requestId: string) =>
            change((current) => (current.includes(requestId) ? current : [...current, requestId])),
        restore: (requestId: string) =>
            change((current) => current.filter((id) => id !== requestId)),
    }
}
