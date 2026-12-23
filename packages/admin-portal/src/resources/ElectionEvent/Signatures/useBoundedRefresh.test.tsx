/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {act, renderHook} from "@testing-library/react"
import {
    MIN_REFRESH_MS,
    REQUESTS_REFRESH_MS,
    boundedInterval,
    useBoundedRefresh,
} from "./useBoundedRefresh"

const setVisibility = (state: "visible" | "hidden") =>
    Object.defineProperty(document, "visibilityState", {configurable: true, get: () => state})

/** Advances the clock, settling each read's promises between ticks. */
const advance = async (ms: number) => {
    await act(async () => {
        await jest.advanceTimersByTimeAsync(ms)
    })
}

/** Shows the page the way a browser returning to the tab does: both events. */
const show = async () => {
    setVisibility("visible")
    await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"))
        window.dispatchEvent(new Event("focus"))
    })
}

beforeEach(() => {
    jest.useFakeTimers({doNotFake: ["queueMicrotask", "nextTick", "setImmediate"]})
    setVisibility("visible")
})
afterEach(() => {
    jest.useRealTimers()
})

describe("boundedInterval", () => {
    it("raises short intervals to the floor and turns off at zero", () => {
        expect(boundedInterval(1)).toBe(MIN_REFRESH_MS)
        expect(boundedInterval(REQUESTS_REFRESH_MS)).toBe(REQUESTS_REFRESH_MS)
        expect(boundedInterval(0)).toBe(0)
        expect(boundedInterval(-5)).toBe(0)
    })
})

describe("useBoundedRefresh", () => {
    it("never reads more often than the floor, whatever is asked", async () => {
        const refresh = jest.fn()
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: 1}))
        await advance(MIN_REFRESH_MS - 1)
        expect(refresh).not.toHaveBeenCalled()
        await advance(1)
        expect(refresh).toHaveBeenCalledTimes(1)
        await advance(MIN_REFRESH_MS * 3)
        expect(refresh).toHaveBeenCalledTimes(4)
    })

    it("runs one read at a time", async () => {
        let finish: () => void = () => undefined
        const refresh = jest.fn(
            () =>
                new Promise<void>((resolve) => {
                    finish = resolve
                })
        )
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        await advance(MIN_REFRESH_MS * 5)
        expect(refresh).toHaveBeenCalledTimes(1)
        await act(async () => finish())
        await advance(MIN_REFRESH_MS)
        expect(refresh).toHaveBeenCalledTimes(2)
    })

    it("keeps going after a failed read", async () => {
        const refresh = jest.fn().mockRejectedValueOnce(new Error("offline"))
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        await advance(MIN_REFRESH_MS)
        await advance(MIN_REFRESH_MS)
        expect(refresh).toHaveBeenCalledTimes(2)
    })

    it("does not read while the page is hidden, and catches up once shown", async () => {
        const refresh = jest.fn()
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        setVisibility("hidden")
        await advance(MIN_REFRESH_MS * 4)
        expect(refresh).not.toHaveBeenCalled()
        setVisibility("visible")
        await act(async () => {
            document.dispatchEvent(new Event("visibilitychange"))
        })
        expect(refresh).toHaveBeenCalledTimes(1)
    })

    it("does not read on focus when the last read is recent", async () => {
        const refresh = jest.fn()
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        await act(async () => {
            window.dispatchEvent(new Event("focus"))
        })
        expect(refresh).not.toHaveBeenCalled()
    })

    it("makes the next tick wait after a read on showing the page", async () => {
        const refresh = jest.fn()
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        await advance(MIN_REFRESH_MS)
        expect(refresh).toHaveBeenCalledTimes(1)
        // Hidden through the next tick, shown again just before the one after.
        setVisibility("hidden")
        await advance(MIN_REFRESH_MS * 2 - 1)
        await show()
        expect(refresh).toHaveBeenCalledTimes(2)
        // That tick is 1 ms after the read on showing: it must not read.
        await advance(1)
        expect(refresh).toHaveBeenCalledTimes(2)
        await advance(MIN_REFRESH_MS - 1)
        expect(refresh).toHaveBeenCalledTimes(2)
        await advance(1)
        expect(refresh).toHaveBeenCalledTimes(3)
    })

    it("reads once when the page is shown with both events", async () => {
        const refresh = jest.fn()
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        setVisibility("hidden")
        await advance(MIN_REFRESH_MS * 3)
        await show()
        await show()
        expect(refresh).toHaveBeenCalledTimes(1)
    })

    it("keeps every pair of reads at least the floor apart, ticks and shows mixed", async () => {
        const reads: number[] = []
        const refresh = jest.fn(() => {
            reads.push(Date.now())
        })
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: 1}))
        const hidden = async (ms: number) => {
            setVisibility("hidden")
            await advance(ms)
        }
        await advance(MIN_REFRESH_MS)
        await hidden(MIN_REFRESH_MS * 2 - 1)
        await show()
        await advance(1)
        await show()
        await advance(MIN_REFRESH_MS / 2)
        await show()
        await hidden(MIN_REFRESH_MS + 1)
        await show()
        await advance(MIN_REFRESH_MS - 1)
        await show()
        await advance(MIN_REFRESH_MS * 3)
        expect(reads.length).toBeGreaterThanOrEqual(5)
        const gaps = reads.slice(1).map((at, index) => at - reads[index])
        expect(gaps.filter((gap) => gap < MIN_REFRESH_MS)).toEqual([])
    })

    it("stops every timer and listener with the component", async () => {
        const refresh = jest.fn()
        const {unmount} = renderHook(() => useBoundedRefresh(refresh, {refreshMs: MIN_REFRESH_MS}))
        await advance(MIN_REFRESH_MS)
        expect(refresh).toHaveBeenCalledTimes(1)
        unmount()
        expect(jest.getTimerCount()).toBe(0)
        await advance(MIN_REFRESH_MS * 10)
        await act(async () => {
            window.dispatchEvent(new Event("focus"))
            document.dispatchEvent(new Event("visibilitychange"))
        })
        expect(refresh).toHaveBeenCalledTimes(1)
    })

    it("does nothing when turned off", async () => {
        const refresh = jest.fn()
        renderHook(() => useBoundedRefresh(refresh, {refreshMs: 0}))
        renderHook(() => useBoundedRefresh(refresh, {enabled: false}))
        expect(jest.getTimerCount()).toBe(0)
        await advance(REQUESTS_REFRESH_MS * 2)
        expect(refresh).not.toHaveBeenCalled()
    })
})
