/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect} from "react"
import {act, render, screen, waitFor} from "@testing-library/react"
import {InMemoryCache, useLazyQuery} from "@apollo/client"
import {MockedProvider, type MockedResponse} from "@apollo/client/testing"
import {QueryClient, QueryClientProvider} from "@tanstack/react-query"
import {FETCH_ELECTIONS_TREE} from "@/queries/GetElectionEventsTree"
import {
    notifyConfigurationPackageElectionImported,
    useConfigurationPackageElectionTreeRefresh,
} from "./useConfigurationPackageElectionRefresh"
import {importedElectionEventIds} from "./usePendingConfigurationPackageRefresh"

const TENANT = "11111111-1111-4111-8111-111111111111"
const OPERATOR = "operator-1"
const A = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
const B = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"
const C = "cccccccc-cccc-4ccc-8ccc-cccccccccccc"

jest.mock("@/providers/TenantContextProvider", () => ({
    useTenantStore: () => ["11111111-1111-4111-8111-111111111111", () => undefined],
}))
const mockRefreshToken = jest.fn(() => Promise.resolve())
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        userId: "operator-1",
        updateTokenAndPermissionLabels: () => mockRefreshToken(),
    }),
}))
beforeEach(() => mockRefreshToken.mockReset().mockImplementation(() => Promise.resolve()))
// The menu's other dependencies are not under test; nothing else is mocked.

const elections = (eventId: string, ids: string[]) => ({
    sequent_backend_election: ids.map((id) => ({
        id,
        created_at: null,
        presentation: null,
        election_event_id: eventId,
        image_document_id: null,
    })),
})
const tree = (eventId: string, ids: string[]): MockedResponse => ({
    request: {query: FETCH_ELECTIONS_TREE, variables: {tenantId: TENANT, electionEventId: eventId}},
    result: {data: elections(eventId, ids)},
})

/** The menu's expanded elections tree: a lazy, cache-first read of one event. */
const ElectionsTree: React.FC<{eventId: string}> = ({eventId}) => {
    const [load, {data}] = useLazyQuery(FETCH_ELECTIONS_TREE)
    useEffect(() => {
        void load({variables: {tenantId: TENANT, electionEventId: eventId}})
    }, [eventId, load])
    return (
        <ul aria-label={`elections of ${eventId}`}>
            {data?.sequent_backend_election.map((e: {id: string}) => (
                <li key={e.id}>{e.id}</li>
            ))}
        </ul>
    )
}

const Menu: React.FC<{eventId: string; refetchEvents: () => Promise<unknown>}> = ({
    eventId,
    refetchEvents,
}) => {
    useConfigurationPackageElectionTreeRefresh(refetchEvents)
    return <ElectionsTree eventId={eventId} />
}

const cachedTree = (cache: InMemoryCache, eventId: string) =>
    cache
        .readQuery<ReturnType<typeof elections>>({
            query: FETCH_ELECTIONS_TREE,
            variables: {tenantId: TENANT, electionEventId: eventId},
        })
        ?.sequent_backend_election.map((e) => e.id)

const setup = (mocks: MockedResponse[], stale: Record<string, string[]> = {[A]: ["a-old"]}) => {
    const cache = new InMemoryCache({addTypename: false})
    // Events opened before Apply: their trees are cached, and stale.
    for (const [eventId, ids] of Object.entries(stale)) {
        cache.writeQuery({
            query: FETCH_ELECTIONS_TREE,
            variables: {tenantId: TENANT, electionEventId: eventId},
            data: elections(eventId, ids),
        })
    }
    const queryClient = new QueryClient({defaultOptions: {queries: {retry: false}}})
    const refetchEvents = jest.fn(() => Promise.resolve())
    const ui = (eventId: string) => (
        <QueryClientProvider client={queryClient}>
            <MockedProvider mocks={mocks} cache={cache} addTypename={false}>
                <Menu eventId={eventId} refetchEvents={refetchEvents} />
            </MockedProvider>
        </QueryClientProvider>
    )
    const view = render(ui(A))
    return {
        cache,
        queryClient,
        refetchEvents,
        show: (eventId: string) => view.rerender(ui(eventId)),
    }
}

const listed = (eventId: string) =>
    Array.from(screen.getByRole("list", {name: `elections of ${eventId}`}).children).map(
        (li) => li.textContent
    )

const applyCompletes = async (electionEventIds?: string[]) => {
    await act(async () => {
        notifyConfigurationPackageElectionImported({
            tenantId: TENANT,
            actor: OPERATOR,
            electionEventIds,
        })
    })
}

describe("useConfigurationPackageElectionTreeRefresh", () => {
    it("shows A's imported elections on returning to A after navigating to B during Apply", async () => {
        // B's second answer would only appear if B were wrongly refetched.
        const {refetchEvents, show} = setup([
            tree(B, ["b-1"]),
            tree(A, ["a-old", "a-new"]),
            tree(B, ["b-wrong"]),
        ])
        await waitFor(() => expect(listed(A)).toEqual(["a-old"]))
        show(B)
        await waitFor(() => expect(listed(B)).toEqual(["b-1"]))
        await applyCompletes([A])
        expect(refetchEvents).toHaveBeenCalledTimes(1)
        expect(listed(B)).toEqual(["b-1"])
        show(A)
        await waitFor(() => expect(listed(A)).toEqual(["a-old", "a-new"]))
    })

    it("refreshes both cached events of a primary and companion pair", async () => {
        // C, the companion, is cached and stale too, and not open.
        const {cache, show} = setup([tree(A, ["a-old", "a-new"]), tree(C, ["c-old", "c-new"])], {
            [A]: ["a-old"],
            [C]: ["c-old"],
        })
        await waitFor(() => expect(listed(A)).toEqual(["a-old"]))
        expect(cachedTree(cache, C)).toEqual(["c-old"])
        await applyCompletes([A, C, A])
        await waitFor(() => expect(listed(A)).toEqual(["a-old", "a-new"]))
        // C's cache is current before anyone opens it: opening it reads no network.
        await waitFor(() => expect(cachedTree(cache, C)).toEqual(["c-old", "c-new"]))
        show(C)
        await waitFor(() => expect(listed(C)).toEqual(["c-old", "c-new"]))
    })

    it("refreshes only the event list for an older receipt without ids, not the selection", async () => {
        const {refetchEvents, show} = setup([tree(B, ["b-1"]), tree(B, ["b-wrong"])])
        show(B)
        await waitFor(() => expect(listed(B)).toEqual(["b-1"]))
        await applyCompletes(undefined)
        await applyCompletes(["not-a-uuid"])
        expect(refetchEvents).toHaveBeenCalledTimes(2)
        expect(listed(B)).toEqual(["b-1"])
        show(A)
        await waitFor(() => expect(listed(A)).toEqual(["a-old"]))
    })

    it("invalidates the event page's election lists of exactly the imported events", async () => {
        const {queryClient} = setup([])
        const key = (eventId: string) => [
            "sequent_backend_election",
            "getList",
            {
                pagination: {page: 1, perPage: 100},
                sort: {field: "id", order: "ASC"},
                filter: {election_event_id: eventId},
            },
        ]
        for (const id of [A, B, C]) queryClient.setQueryData(key(id), {data: [], total: 0})
        queryClient.setQueryData(
            ["sequent_backend_contest", "getList", {filter: {election_event_id: A}}],
            {}
        )
        await applyCompletes([A, C])
        expect(queryClient.getQueryState(key(A))?.isInvalidated).toBe(true)
        expect(queryClient.getQueryState(key(C))?.isInvalidated).toBe(true)
        expect(queryClient.getQueryState(key(B))?.isInvalidated).toBe(false)
        expect(
            queryClient.getQueryState([
                "sequent_backend_contest",
                "getList",
                {filter: {election_event_id: A}},
            ])?.isInvalidated
        ).toBe(false)
    })

    it("refreshes the token before reading the imported elections (meta#15594)", async () => {
        // The import wrote the operator's permission labels; the old token lacks them.
        let tokenRefreshed: () => void = () => undefined
        mockRefreshToken.mockImplementation(
            () => new Promise<void>((resolve) => (tokenRefreshed = resolve))
        )
        const {refetchEvents} = setup([tree(A, ["a-old", "a-new"])])
        await waitFor(() => expect(listed(A)).toEqual(["a-old"]))
        await applyCompletes([A])
        expect(mockRefreshToken).toHaveBeenCalledTimes(1)
        expect(refetchEvents).not.toHaveBeenCalled()
        expect(listed(A)).toEqual(["a-old"])
        await act(async () => tokenRefreshed())
        expect(refetchEvents).toHaveBeenCalledTimes(1)
        await waitFor(() => expect(listed(A)).toEqual(["a-old", "a-new"]))
    })

    it("still refreshes the elections when the token refresh fails", async () => {
        mockRefreshToken.mockImplementation(() => Promise.reject(new Error("offline")))
        const {refetchEvents} = setup([tree(A, ["a-old", "a-new"])])
        await waitFor(() => expect(listed(A)).toEqual(["a-old"]))
        await applyCompletes([A])
        await waitFor(() => expect(refetchEvents).toHaveBeenCalledTimes(1))
        await waitFor(() => expect(listed(A)).toEqual(["a-old", "a-new"]))
    })

    it("ignores another operator's or another tenant's import", async () => {
        const {refetchEvents} = setup([tree(A, ["a-wrong"])])
        await waitFor(() => expect(listed(A)).toEqual(["a-old"]))
        await act(async () => {
            notifyConfigurationPackageElectionImported({
                tenantId: TENANT,
                actor: "other",
                electionEventIds: [A],
            })
            notifyConfigurationPackageElectionImported({
                tenantId: "other",
                actor: OPERATOR,
                electionEventIds: [A],
            })
        })
        expect(refetchEvents).not.toHaveBeenCalled()
        expect(mockRefreshToken).not.toHaveBeenCalled()
        expect(listed(A)).toEqual(["a-old"])
    })
})

describe("importedElectionEventIds", () => {
    const receipt = (sections: unknown[]) => ({application: {outcome: "applied", sections}})
    const eventSection = (state: string, detail: unknown) => ({
        section: "election-event",
        status: {state, submission: {taskId: "t", detail}},
    })

    it("reads the primary and companion ids Windmill records for the applied section", () => {
        expect(
            importedElectionEventIds(
                receipt([
                    {
                        section: "trustees",
                        status: {state: "applied", submission: {detail: {electionEventId: B}}},
                    },
                    eventSection("applied", {
                        electionEventId: A,
                        companionEvents: [{electionEventId: C, externalId: "ert", role: "ert"}],
                    }),
                ])
            )
        ).toEqual([A, C])
    })

    it("yields none for an older receipt, an unapplied section or malformed ids", () => {
        expect(importedElectionEventIds(receipt([eventSection("applied", {})]))).toEqual([])
        expect(
            importedElectionEventIds(receipt([eventSection("failed", {electionEventId: A})]))
        ).toEqual([])
        expect(
            importedElectionEventIds(receipt([eventSection("applied", {electionEventId: "x"})]))
        ).toEqual([])
        expect(importedElectionEventIds(null)).toEqual([])
    })
})
