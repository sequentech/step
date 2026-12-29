// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {createContext, useCallback, useContext, useEffect, useState} from "react"
import {useApolloClient} from "@apollo/client"
import {FETCH_DOCUMENT} from "@/queries/FetchDocument"
import {FetchDocumentQuery} from "@/gql/graphql"
import {
    openResultsDatabase,
    ResultsDatabase,
    SqlParam,
} from "@/services/resultsDatabase/resultsDatabase"

interface QueryResult {
    [key: string]: any
}

interface DatabaseContextType {
    /** The open databases, by the document id of their file. */
    databases: Map<string, ResultsDatabase>
    addDatabase: (name: string, database: ResultsDatabase) => void
}

const NO_ROWS: never[] = []

const getMessage = (error: unknown) => (error instanceof Error ? error.message : String(error))

export const DatabaseContext = createContext<DatabaseContextType | null>(null)

export function useDatabaseContext() {
    const context = useContext(DatabaseContext)
    if (!context) throw new Error("useDatabaseContext must be used within a DatabaseProvider")
    return context
}

/** Keeps the last database open, to show its results again at once, and closes the others. */
export function useDatabaseManager() {
    const [databases, setDatabases] = useState(new Map<string, ResultsDatabase>())

    const addDatabase = useCallback(
        (name: string, database: ResultsDatabase) => setDatabases(new Map([[name, database]])),
        []
    )

    useEffect(() => () => databases.forEach((database) => database.close()), [databases])

    return {contextValue: {databases, addDatabase}}
}

/**
 * Manages loading a database and placing it into the global context.
 * This is the primary hook components should use to ensure a database is available.
 */
export function useManagedDatabase(documentId?: string, electionEventId?: string) {
    const {databases, addDatabase} = useDatabaseContext()
    const client = useApolloClient()
    const [failure, setFailure] = useState<{documentId: string; error: string} | null>(null)
    const isReady = !!documentId && databases.has(documentId)

    useEffect(() => {
        if (!documentId || !electionEventId || isReady) return

        const opening = new AbortController()
        const getLink = async () => {
            const {data} = await client.query<FetchDocumentQuery>({
                query: FETCH_DOCUMENT,
                variables: {electionEventId, documentId},
                fetchPolicy: "network-only",
            })
            if (!data.fetchDocument?.url) throw new Error("The results database has no link")
            return data.fetchDocument.url
        }
        const open = async () => {
            setFailure(null)
            try {
                const database = await openResultsDatabase(documentId, getLink, opening.signal)
                if (opening.signal.aborted) database.close()
                else addDatabase(documentId, database)
            } catch (error) {
                if (opening.signal.aborted) return
                console.error("Failed to open the results database:", error)
                setFailure({documentId, error: getMessage(error)})
            }
        }

        open()
        return () => opening.abort()
    }, [documentId, electionEventId, isReady, client, addDatabase])

    return {
        isReady,
        error: failure && failure.documentId === documentId ? failure.error : null,
    }
}

/**
 * Executes a SQL query against a database managed in the context. While the rows of a new
 * query aren't ready, it still returns those of the earlier one.
 */
export function useSQLQuery<T = QueryResult>(
    sql: string,
    params: SqlParam[] = [],
    options: {enabled?: boolean; databaseName?: string} = {}
) {
    const {enabled = true, databaseName} = options
    const {databases} = useDatabaseContext()
    const database = databaseName ? databases.get(databaseName) : undefined
    const queryKey = JSON.stringify([databaseName, sql, params])
    const [result, setResult] = useState<{queryKey?: string; data: T[]; error: string | null}>({
        data: NO_ROWS,
        error: null,
    })

    useEffect(() => {
        if (!enabled || !database) return

        const running = new AbortController()
        const run = async () => {
            try {
                const rows = await database.query(sql, params, running.signal)
                if (running.signal.aborted) return
                setResult({queryKey, data: rows as T[], error: null})
            } catch (error) {
                if (running.signal.aborted) return
                console.error("Failed to query the results database:", error)
                setResult({queryKey, data: NO_ROWS, error: getMessage(error)})
            }
        }

        run()
        return () => running.abort()
        // The key stands for the params, which can be a new array on every render.
    }, [database, enabled, queryKey])

    const isCurrent = !!database && result.queryKey === queryKey
    const error = isCurrent ? result.error : null
    return {
        data: enabled ? result.data : NO_ROWS,
        isReady: !enabled || (isCurrent && !error),
        error,
    }
}
