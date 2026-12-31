/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, renderHook, waitFor} from "@testing-library/react"
import {ApolloClient, ApolloLink, ApolloProvider, InMemoryCache, Observable} from "@apollo/client"
import {TextEncoder, TextDecoder} from "util"

Object.assign(globalThis, {TextEncoder, TextDecoder})

const TENANT_ID = "tenant-1"

jest.mock("@/providers/TenantContextProvider", () => ({
    useTenantStore: () => [TENANT_ID, jest.fn()],
}))
jest.mock("@/providers/AuthContextProvider", () => {
    const {createContext} = require("react")
    return {AuthContext: createContext({})}
})

const {useRefetchTreeMenu, useTreeMenuData} = require("./use-tree-menu-hook")

type TreeRequest = {operationName: string; variables: Record<string, unknown>}

function createClient(requests: Array<TreeRequest>) {
    const link = new ApolloLink(
        (operation) =>
            new Observable((observer) => {
                requests.push({
                    operationName: operation.operationName,
                    variables: operation.variables,
                })
                observer.next({data: {sequent_backend_election_event: []}})
                observer.complete()
            })
    )
    return new ApolloClient({link, cache: new InMemoryCache()})
}

function wrapperFor(client: ApolloClient<unknown>) {
    return ({children}: {children: React.ReactNode}) =>
        React.createElement(ApolloProvider, {client, children})
}

test("useRefetchTreeMenu does not watch the tree query", () => {
    const requests: Array<TreeRequest> = []
    const client = createClient(requests)
    const wrapper = wrapperFor(client)

    const hooks = Array.from({length: 20}, () => renderHook(() => useRefetchTreeMenu(), {wrapper}))

    expect(client.getObservableQueries("all").size).toBe(0)
    expect(requests).toHaveLength(0)
    hooks.forEach(({unmount}) => unmount())
})

test.each([
    ["archived", true],
    ["active", false],
])("useRefetchTreeMenu refetches the %s tree the sidebar is showing", async (_tab, isArchived) => {
    const requests: Array<TreeRequest> = []
    const client = createClient(requests)
    const wrapper = wrapperFor(client)

    const tree = renderHook(() => useTreeMenuData(isArchived), {wrapper})
    await waitFor(() => expect(tree.result.current.loading).toBe(false))
    const refetcher = renderHook(() => useRefetchTreeMenu(), {wrapper})

    expect(client.getObservableQueries("active").size).toBe(1)
    requests.length = 0

    await act(async () => {
        await refetcher.result.current()
    })

    expect(requests).toEqual([
        {
            operationName: "election_events_tree",
            variables: {tenantId: TENANT_ID, isArchived},
        },
    ])
    refetcher.unmount()
    tree.unmount()
})

test("useRefetchTreeMenu does nothing when the sidebar tree is not mounted", async () => {
    const warn = jest.spyOn(console, "warn").mockImplementation(() => undefined)
    const requests: Array<TreeRequest> = []
    const client = createClient(requests)
    const refetcher = renderHook(() => useRefetchTreeMenu(), {wrapper: wrapperFor(client)})

    await act(async () => {
        await refetcher.result.current()
    })

    expect(requests).toHaveLength(0)
    refetcher.unmount()
    warn.mockRestore()
})

// Jest fails a test that leaves a rejection unhandled.
test("a failed refetch whose promise is discarded is not an unhandled rejection", async () => {
    const debug = jest.spyOn(console, "debug").mockImplementation(() => undefined)
    let failing = false
    let failures = 0
    const link = new ApolloLink(
        () =>
            new Observable((observer) => {
                if (failing) {
                    failures += 1
                    observer.error(new Error("network down"))
                    return
                }
                observer.next({data: {sequent_backend_election_event: []}})
                observer.complete()
            })
    )
    const client = new ApolloClient({link, cache: new InMemoryCache()})
    const wrapper = wrapperFor(client)
    const tree = renderHook(() => useTreeMenuData(false), {wrapper})
    await waitFor(() => expect(tree.result.current.loading).toBe(false))
    const refetcher = renderHook(() => useRefetchTreeMenu(), {wrapper})

    failing = true
    await act(async () => {
        void refetcher.result.current()
        await new Promise((resolve) => setTimeout(resolve, 50))
    })

    expect(failures).toBe(1)
    refetcher.unmount()
    tree.unmount()
    debug.mockRestore()
})
