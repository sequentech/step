/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, renderHook, waitFor} from "@testing-library/react"
import {FETCH_DOCUMENT} from "@/queries/FetchDocument"
import {
    openResultsDatabase,
    ResultsDatabase,
    Row,
    SqlParam,
} from "@/services/resultsDatabase/resultsDatabase"
import {
    DatabaseContext,
    useDatabaseContext,
    useDatabaseManager,
    useManagedDatabase,
    useSQLQuery,
} from "./useSQLiteDatabase"

const mockRequestLink = jest.fn()
const mockClient = {query: mockRequestLink}
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useApolloClient: () => mockClient,
}))
jest.mock("@/services/resultsDatabase/resultsDatabase", () => ({openResultsDatabase: jest.fn()}))
const mockOpen = jest.mocked(openResultsDatabase)

function deferred<T>() {
    let resolve!: (value: T) => void
    let reject!: (error: Error) => void
    const promise = new Promise<T>((done, failed) => {
        resolve = done
        reject = failed
    })
    return {promise, resolve, reject}
}

const createDatabase = (rows: Row[] = []): jest.Mocked<ResultsDatabase> => ({
    query: jest.fn(async (_sql: string, _params: SqlParam[], _signal: AbortSignal) => rows),
    close: jest.fn(),
})

function Wrapper({children}: {children: React.ReactNode}) {
    const {contextValue} = useDatabaseManager()
    return React.createElement(DatabaseContext.Provider, {value: contextValue}, children)
}

const openDocument = (initialId: string) =>
    renderHook(
        ({documentId}) => {
            const state = useManagedDatabase(documentId, "event")
            return {...state, databases: useDatabaseContext().databases}
        },
        {initialProps: {documentId: initialId}, wrapper: Wrapper}
    )

const queryDatabases = (databases: Map<string, ResultsDatabase>, databaseName: string) =>
    renderHook(
        (props) => useSQLQuery("SELECT * FROM results WHERE area_id = ?", [props.area], props),
        {
            initialProps: {databaseName, area: "north", enabled: true},
            wrapper: ({children}: {children: React.ReactNode}) =>
                React.createElement(
                    DatabaseContext.Provider,
                    {value: {databases, addDatabase: jest.fn()}},
                    children
                ),
        }
    )

beforeEach(() => {
    jest.clearAllMocks()
    jest.spyOn(console, "error").mockImplementation(() => undefined)
})

test("a database that opens late is closed and never becomes that of another document", async () => {
    const [a, b] = [deferred<ResultsDatabase>(), deferred<ResultsDatabase>()]
    mockOpen.mockReturnValueOnce(a.promise).mockReturnValueOnce(b.promise)
    const {result, rerender} = openDocument("A")
    const [, , openingA] = mockOpen.mock.calls[0]
    rerender({documentId: "B"})
    expect(openingA.aborted).toBe(true)

    const [databaseA, databaseB] = [createDatabase(), createDatabase()]
    await act(async () => a.resolve(databaseA))
    expect(result.current.isReady).toBe(false)
    expect(result.current.databases.size).toBe(0)
    expect(databaseA.close).toHaveBeenCalled()

    await act(async () => b.resolve(databaseB))
    expect(result.current.isReady).toBe(true)
    expect(Array.from(result.current.databases)).toEqual([["B", databaseB]])
})

test("the current database stays when an earlier one opens after it", async () => {
    const a = deferred<ResultsDatabase>()
    const databaseB = createDatabase()
    mockOpen.mockReturnValueOnce(a.promise).mockResolvedValueOnce(databaseB)
    const {result, rerender} = openDocument("A")
    rerender({documentId: "B"})
    await waitFor(() => expect(result.current.isReady).toBe(true))

    await act(async () => a.resolve(createDatabase()))
    expect(Array.from(result.current.databases)).toEqual([["B", databaseB]])
    expect(databaseB.close).not.toHaveBeenCalled()
})

test("only the last database stays open", async () => {
    const [databaseA, databaseB] = [createDatabase(), createDatabase()]
    mockOpen.mockResolvedValueOnce(databaseA).mockResolvedValueOnce(databaseB)
    const {result, rerender} = openDocument("A")
    await waitFor(() => expect(result.current.isReady).toBe(true))
    expect(databaseA.close).not.toHaveBeenCalled()

    rerender({documentId: "B"})
    await waitFor(() => expect(result.current.isReady).toBe(true))
    expect(databaseA.close).toHaveBeenCalled()
    expect(databaseB.close).not.toHaveBeenCalled()
})

test("a database that is open doesn't open again", async () => {
    mockOpen.mockResolvedValue(createDatabase())
    const {result, rerender} = openDocument("A")
    await waitFor(() => expect(result.current.isReady).toBe(true))
    rerender({documentId: "A"})

    expect(mockOpen).toHaveBeenCalledTimes(1)
})

test("a failure to open cannot expose the previous database as ready", async () => {
    mockOpen
        .mockResolvedValueOnce(createDatabase())
        .mockRejectedValueOnce(new Error("download unavailable"))
    const {result, rerender} = openDocument("A")
    await waitFor(() => expect(result.current.isReady).toBe(true))
    rerender({documentId: "B"})
    await waitFor(() => expect(result.current.error).toBe("download unavailable"))
    expect(result.current.isReady).toBe(false)

    rerender({documentId: "A"})
    expect(result.current).toMatchObject({isReady: true, error: null})
})

test("every link is requested to the server, because the earlier one can have expired", async () => {
    mockOpen.mockResolvedValue(createDatabase())
    mockRequestLink.mockResolvedValue({data: {fetchDocument: {url: "link"}}})
    openDocument("A")
    const [documentId, getLink] = mockOpen.mock.calls[0]
    expect(documentId).toBe("A")
    expect(mockRequestLink).not.toHaveBeenCalled()

    expect(await getLink()).toBe("link")
    expect(mockRequestLink).toHaveBeenCalledWith({
        query: FETCH_DOCUMENT,
        variables: {electionEventId: "event", documentId: "A"},
        fetchPolicy: "network-only",
    })

    mockRequestLink.mockResolvedValue({data: {fetchDocument: null}})
    await expect(getLink()).rejects.toThrow("no link")
})

test("a query error cannot certify the previous document rows as ready", async () => {
    const broken = createDatabase()
    broken.query.mockRejectedValue(new Error("missing result table"))
    const databases = new Map([
        ["A", createDatabase([{count: 42}])],
        ["B", broken],
    ])
    const {result, rerender} = queryDatabases(databases, "A")
    await waitFor(() => expect(result.current.isReady).toBe(true))
    expect(result.current.data).toEqual([{count: 42}])

    rerender({databaseName: "B", area: "north", enabled: true})
    expect(result.current.isReady).toBe(false)
    await waitFor(() => expect(result.current.error).toBe("missing result table"))
    expect(result.current.isReady).toBe(false)
    expect(result.current.data).toEqual([])
})

test("the rows of an earlier query that arrive late are never those of the current one", async () => {
    const [north, south] = [deferred<Row[]>(), deferred<Row[]>()]
    const database = createDatabase()
    database.query.mockReturnValueOnce(north.promise).mockReturnValueOnce(south.promise)
    const {result, rerender} = queryDatabases(new Map([["A", database]]), "A")
    rerender({databaseName: "A", area: "south", enabled: true})
    const [, , northSignal] = database.query.mock.calls[0]
    expect(northSignal.aborted).toBe(true)

    await act(async () => south.resolve([{area: "south"}]))
    await act(async () => north.resolve([{area: "north"}]))
    expect(result.current).toEqual({data: [{area: "south"}], isReady: true, error: null})
})

test("a disabled query has no rows, not even those of an earlier one", async () => {
    const database = createDatabase([{area: "north"}])
    const {result, rerender} = queryDatabases(new Map([["A", database]]), "A")
    await waitFor(() => expect(result.current.isReady).toBe(true))
    rerender({databaseName: "A", area: "north", enabled: false})

    expect(result.current).toEqual({data: [], isReady: true, error: null})
    expect(database.query).toHaveBeenCalledTimes(1)
})
