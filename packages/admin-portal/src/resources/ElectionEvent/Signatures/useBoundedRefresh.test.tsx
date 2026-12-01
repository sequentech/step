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
