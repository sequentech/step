// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useEffect, useState} from "react"

interface JsonState<T> {
    url?: string
    data?: T
    hasFailed?: boolean
}

export const fetchJson = async <T>(url: string, signal?: AbortSignal): Promise<T> => {
    const response = await fetch(url, {signal})
    if (!response.ok) {
        throw new Error(`HTTP ${response.status}`)
    }
    return response.json()
}

/** Loads the JSON at `url`. The previous one is dropped as soon as `url` changes. */
export const useJson = <T>(url: string | undefined): JsonState<T> => {
    const [state, setState] = useState<JsonState<T>>({})

    useEffect(() => {
        if (!url) return

        const request = new AbortController()
        const load = async () => {
            try {
                setState({url, data: await fetchJson<T>(url, request.signal)})
            } catch (error) {
                if (!request.signal.aborted) {
                    console.warn(`Unable to load ${url}`, error)
                    setState({url, hasFailed: true})
                }
            }
        }
        void load()

        return () => request.abort()
    }, [url])

    return state.url === url ? state : {url}
}
