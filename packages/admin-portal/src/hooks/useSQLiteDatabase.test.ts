/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {renderHook, waitFor} from "@testing-library/react"
import {DatabaseContext, useDatabaseManager, useManagedDatabase} from "./useSQLiteDatabase"

const mockGet = jest.fn()
const mockLinkRequest = jest.fn()
jest.mock("idb", () => ({openDB: async () => ({get: mockGet, put: jest.fn()})}))
jest.mock("sql.js", () => ({
    __esModule: true,
    default: async () => ({Database: class {}}),
}))
type LinkQueryOptions = {skip?: boolean; variables: {documentId?: string}}
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useQuery: (_query: unknown, options: LinkQueryOptions) => {
        if (!options.skip) mockLinkRequest(options.variables.documentId)
        return {loading: false, data: undefined}
    },
}))

function Wrapper({children}: {children: React.ReactNode}) {
    const {contextValue} = useDatabaseManager()
    return React.createElement(DatabaseContext.Provider, {value: contextValue}, children)
}

const load = () => renderHook(() => useManagedDatabase("A", "event"), {wrapper: Wrapper})

beforeEach(() => jest.clearAllMocks())

// Each request for a link is recorded in the electoral log.
test("a database the browser already holds asks for no link", async () => {
    mockGet.mockResolvedValue(new Uint8Array([11]))
    const {result} = load()
    await waitFor(() => expect(result.current.isReady).toBe(true))
    expect(mockLinkRequest).not.toHaveBeenCalled()
})

test("a database the browser does not hold asks for its link", async () => {
    mockGet.mockResolvedValue(undefined)
    load()
    await waitFor(() => expect(mockLinkRequest).toHaveBeenCalledWith("A"))
})
