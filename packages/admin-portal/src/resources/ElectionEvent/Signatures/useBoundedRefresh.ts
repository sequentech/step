// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useEffect, useRef} from "react"

/** How often a signing list is read again while the page is visible. */
export const REQUESTS_REFRESH_MS = 30_000
/** No list is read more often than this, whatever the caller asks for. */
export const MIN_REFRESH_MS = 10_000

/** The interval actually used: 0 (or less) turns refreshing off, anything else
 * is raised to the floor. */
export const boundedInterval = (refreshMs: number): number =>
    refreshMs > 0 ? Math.max(refreshMs, MIN_REFRESH_MS) : 0

const visible = () => typeof document === "undefined" || document.visibilityState !== "hidden"

/**
 * Calls `refresh` every `refreshMs` (floored at MIN_REFRESH_MS) while the page
 * is visible, and when it is shown again if the last read is at least that
 * old. Both paths share one bound: no read starts sooner than the interval
 * after the previous one, so a read on showing the page makes the next tick
 * wait. One read at a time: a tick while one is in flight is skipped. Every
 * timer and listener goes with the component.
 *
 * Only for reads: it never retries or replays a write.
 */
export function useBoundedRefresh(
    refresh: () => Promise<unknown> | unknown,
    {refreshMs = REQUESTS_REFRESH_MS, enabled = true}: {refreshMs?: number; enabled?: boolean} = {}
) {
    const refreshRef = useRef(refresh)
    refreshRef.current = refresh

    useEffect(() => {
        const interval = boundedInterval(refreshMs)
        if (!enabled || interval === 0) return

        let active = true
        let inFlight = false
        let last = Date.now()
        // The bound, for the tick and for showing the page alike.
        const due = () => Date.now() - last >= interval
        const run = () => {
            if (!active || inFlight || !visible() || !due()) return
            inFlight = true
            last = Date.now()
            Promise.resolve()
                .then(() => refreshRef.current())
                // A failed read leaves the list as it was; the next tick tries again.
                .catch(() => undefined)
                .finally(() => {
                    inFlight = false
                })
        }
        const timer = setInterval(run, interval)
        const onShown = () => run()
        document.addEventListener("visibilitychange", onShown)
        window.addEventListener("focus", onShown)
        return () => {
            active = false
            clearInterval(timer)
            document.removeEventListener("visibilitychange", onShown)
            window.removeEventListener("focus", onShown)
        }
    }, [enabled, refreshMs])
}
