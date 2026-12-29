// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {Database} from "@sqlite.org/sqlite-wasm"
import {isReadError, openReadOnlyDatabase} from "./readOnlyDatabase"
import type {Row, SqlParam} from "./resultsDatabase"
import {openResultsFile} from "./resultsFile"

/** The page first asks to open a document, and then for the rows of each query. */
export type Question = {link?: string} & ({documentId: string} | {sql: string; params: SqlParam[]})

export type Answer =
    | {rows: Row[]}
    /** The answer can be another if the page asks again with a new link to the document. */
    | {error: string; needsLink: boolean}

/** Answers the questions of the page about the results database of one document. */
export const createResultsReader = () => {
    let link: string | undefined
    let database: Database

    return async (question: Question): Promise<Answer> => {
        link = question.link ?? link
        try {
            if ("sql" in question) {
                return {rows: database.selectObjects(question.sql, question.params)}
            }

            const file = await openResultsFile(question.documentId, () => link)
            if (!file) return {error: "The browser has no copy of the document", needsLink: true}
            database = await openReadOnlyDatabase(file)
            return {rows: []}
        } catch (error) {
            return {
                error: error instanceof Error ? error.message : String(error),
                needsLink: isReadError(error),
            }
        }
    }
}
