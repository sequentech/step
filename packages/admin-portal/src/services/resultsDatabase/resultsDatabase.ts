// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {Answer, Question} from "./resultsReader"

export type SqlParam = string | number | null
export type Row = Record<string, unknown>

export interface ResultsDatabase {
    /** Queries run one at a time. One that is aborted before its turn doesn't run. */
    query: (sql: string, params: SqlParam[], signal: AbortSignal) => Promise<Row[]>
    close: () => void
}

/**
 * Opens the results database of a document in a worker, so that neither downloading it nor
 * its queries stop the page. Aborting the signal stops the download.
 */
export const openResultsDatabase = async (
    documentId: string,
    getLink: () => Promise<string>,
    signal: AbortSignal
): Promise<ResultsDatabase> => {
    const worker = new Worker(new URL("./results.worker.ts", import.meta.url))
    const close = () => worker.terminate()

    const ask = (question: Question) =>
        new Promise<Answer>((resolve, reject) => {
            worker.onmessage = ({data}: MessageEvent<Answer>) => resolve(data)
            // There is no message if the browser couldn't load the worker.
            worker.onerror = ({message}) =>
                reject(new Error(message || "Failed to load the worker of the results database"))
            worker.postMessage(question)
        })

    const getRows = async (question: Question): Promise<Row[]> => {
        let answer = await ask(question)
        if ("error" in answer && answer.needsLink) {
            answer = await ask({...question, link: await getLink()})
        }
        if ("error" in answer) throw new Error(answer.error)
        return answer.rows
    }

    signal.addEventListener("abort", close)
    try {
        await getRows({documentId})
    } catch (error) {
        close()
        throw error
    } finally {
        signal.removeEventListener("abort", close)
    }

    let previous: Promise<unknown> = Promise.resolve()
    return {
        query: (sql, params, querySignal) => {
            const rows = previous.then(() => {
                querySignal.throwIfAborted()
                return getRows({sql, params})
            })
            previous = rows.catch(() => undefined)
            return rows
        },
        close,
    }
}
