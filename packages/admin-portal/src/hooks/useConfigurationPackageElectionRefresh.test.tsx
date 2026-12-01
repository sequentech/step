/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {act, renderHook} from "@testing-library/react"
import {
    notifyConfigurationPackageElectionImported,
    useConfigurationPackageElectionTreeRefresh,
} from "./useConfigurationPackageElectionRefresh"

const TENANT = "11111111-1111-4111-8111-111111111111"
const OPERATOR = "operator-1"
const EVENT_A = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
const EVENT_B = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"

jest.mock("@/providers/TenantContextProvider", () => ({
    useTenantStore: () => ["11111111-1111-4111-8111-111111111111", () => undefined],
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({userId: "operator-1"}),
}))

/** The verified Apply receipt's signal, as the pending-apply watcher sends it. */
const applyCompletes = async (scope = {tenantId: TENANT, actor: OPERATOR}) => {
    await act(async () => {
        notifyConfigurationPackageElectionImported(scope)
    })
}

const setup = (expanded: string | null) => {
    const refetchEvents = jest.fn(() => Promise.resolve())
    const refetchElections = jest.fn((_eventId: string) => Promise.resolve())
    const hook = renderHook(
        ({eventId}: {eventId: string | null}) =>
            useConfigurationPackageElectionTreeRefresh(refetchEvents, eventId, refetchElections),
        {initialProps: {eventId: expanded}}
    )
    return {refetchEvents, refetchElections, ...hook}
}

describe("useConfigurationPackageElectionTreeRefresh", () => {
    it("reads the expanded event's elections tree again, not only the event list", async () => {
        // The stale tree: before the fix, only the list was refetched.
        const {refetchEvents, refetchElections} = setup(EVENT_A)
        await applyCompletes()
        expect(refetchEvents).toHaveBeenCalledTimes(1)
        expect(refetchElections).toHaveBeenCalledTimes(1)
        expect(refetchElections).toHaveBeenCalledWith(EVENT_A)
    })

    it("refreshes the event expanded when Apply completes, after navigating during Apply", async () => {
        const {refetchEvents, refetchElections, rerender} = setup(EVENT_A)
        // The operator opens another event while the task is still running.
        rerender({eventId: EVENT_B})
        await applyCompletes()
        expect(refetchElections.mock.calls).toEqual([[EVENT_B]])
        expect(refetchEvents).toHaveBeenCalledTimes(1)
    })

    it("refreshes only the list when no event is expanded", async () => {
        const {refetchEvents, refetchElections} = setup(null)
        await applyCompletes()
        expect(refetchEvents).toHaveBeenCalledTimes(1)
        expect(refetchElections).not.toHaveBeenCalled()
    })

    it("ignores another tenant's or another operator's import", async () => {
        const {refetchEvents, refetchElections} = setup(EVENT_A)
        await applyCompletes({tenantId: "other-tenant", actor: OPERATOR})
        await applyCompletes({tenantId: TENANT, actor: "someone-else"})
        expect(refetchEvents).not.toHaveBeenCalled()
        expect(refetchElections).not.toHaveBeenCalled()
    })

    it("reads each once per completed import, and nothing after unmount", async () => {
        const {refetchEvents, refetchElections, unmount} = setup(EVENT_A)
        await applyCompletes()
        await applyCompletes()
        expect(refetchEvents).toHaveBeenCalledTimes(2)
        expect(refetchElections).toHaveBeenCalledTimes(2)
        unmount()
        await applyCompletes()
        expect(refetchEvents).toHaveBeenCalledTimes(2)
        expect(refetchElections).toHaveBeenCalledTimes(2)
    })

    it("still refreshes the list when the tree read fails, even synchronously", async () => {
        const refetchEvents = jest.fn(() => Promise.resolve())
        const refetchElections = jest.fn((_eventId: string): Promise<unknown> => {
            throw new Error("lazy query not ready")
        })
        renderHook(() =>
            useConfigurationPackageElectionTreeRefresh(refetchEvents, EVENT_A, refetchElections)
        )
        await applyCompletes()
        expect(refetchEvents).toHaveBeenCalledTimes(1)
        expect(refetchElections).toHaveBeenCalledWith(EVENT_A)
    })

    it("does not fail the refresh when the list read rejects", async () => {
        const refetchEvents = jest.fn(() => Promise.reject(new Error("offline")))
        const refetchElections = jest.fn((_eventId: string) => Promise.resolve())
        renderHook(() =>
            useConfigurationPackageElectionTreeRefresh(refetchEvents, EVENT_A, refetchElections)
        )
        await applyCompletes()
        expect(refetchElections).toHaveBeenCalledWith(EVENT_A)
    })
})
