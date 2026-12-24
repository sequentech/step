// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import type {IElectionEventPresentation} from "@sequentech/ui-core"

export interface ElectionEventConfigDocument {
    id: string
    tenant_id: string
    election_event_id: string
    election_event_presentation: IElectionEventPresentation
}

export const getElectionEventConfigUrl = (
    publicBucketUrl: string,
    tenantId: string | undefined,
    eventId: string | undefined
): string => `${publicBucketUrl}tenant-${tenantId}/event-${eventId}/election_event_config.json`

// The page waits for this file before showing an event, so a bucket that
// stalls without answering must not hold it on the loader forever.
export const ELECTION_EVENT_CONFIG_TIMEOUT_MS = 5000

// Create one loader per App mount. Share startup requests (including StrictMode
// effect replay), without retaining stale configuration across page reloads.
export const createElectionEventConfigLoader = (timeoutMs = ELECTION_EVENT_CONFIG_TIMEOUT_MS) => {
    let current: {url: string; promise: Promise<ElectionEventConfigDocument>} | undefined
    return (url: string): Promise<ElectionEventConfigDocument> => {
        if (current?.url === url) {
            return current.promise
        }
        const controller = new AbortController()
        const request = (async () => {
            const response = await fetch(url, {signal: controller.signal})
            if (!response.ok) {
                throw new Error(`HTTP ${response.status}`)
            }
            return (await response.json()) as ElectionEventConfigDocument
        })()
        let timer: ReturnType<typeof setTimeout> | undefined
        const timeout = new Promise<never>((_, reject) => {
            timer = setTimeout(() => {
                controller.abort()
                reject(new Error(`Election event config timed out after ${timeoutMs} ms`))
            }, timeoutMs)
        })
        const promise = Promise.race([request, timeout]).finally(() => clearTimeout(timer))
        // The aborted request rejects after the race is settled; nothing waits on it.
        void request.catch(() => undefined)
        current = {url, promise}
        void promise.catch(() => {
            // An old failed request must not evict a newer event's request.
            if (current?.promise === promise) {
                current = undefined
            }
        })
        return promise
    }
}
