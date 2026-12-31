// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {openDB} from "idb"
import {ReadableFile, wholeFile} from "./readOnlyDatabase"
import {remoteFile} from "./remoteFile"

const IDB_NAME = "sqlite-databases"
const IDB_STORE_NAME = "database-cache"

/** A smaller file arrives complete with the first request. */
export const FIRST_REQUEST_SIZE = 2 * 1024 * 1024
const PARTIAL_CONTENT = 206

/** Where the header of an SQLite file has each value, in bytes. */
const HEADER_SIZE = 100
const PAGE_SIZE_POSITION = 16
const PAGE_COUNT_POSITION = 28
const USER_VERSION_POSITION = 60

/** A tally marks with it the files that it prepares to be read in parts. */
const READABLE_IN_PARTS = 1

const openStore = () =>
    openDB(IDB_NAME, 1, {
        upgrade(db) {
            db.createObjectStore(IDB_STORE_NAME)
        },
    })

const readHeader = (bytes: Uint8Array) => {
    if (bytes.length < HEADER_SIZE) return {size: bytes.length, isReadableInParts: false}

    const header = new DataView(bytes.buffer, bytes.byteOffset, HEADER_SIZE)
    // The largest size of a page doesn't fit in the header, which has a 1 instead.
    const pageSize = header.getUint16(PAGE_SIZE_POSITION)
    return {
        size: (pageSize === 1 ? 65536 : pageSize) * header.getUint32(PAGE_COUNT_POSITION),
        isReadableInParts: header.getUint32(USER_VERSION_POSITION) === READABLE_IN_PARTS,
    }
}

const download = async (link: string): Promise<Uint8Array> => {
    const response = await fetch(link)
    if (!response.ok) {
        throw new Error(`Failed to download the results database: status ${response.status}`)
    }
    return new Uint8Array(await response.arrayBuffer())
}

/** Returns nothing if the browser can't request a part of a file or the storage can't send it. */
const downloadStart = async (link: string) => {
    try {
        const response = await fetch(link, {
            headers: {Range: `bytes=0-${FIRST_REQUEST_SIZE - 1}`},
        })
        if (!response.ok) return null

        const bytes = new Uint8Array(await response.arrayBuffer())
        const {size, isReadableInParts} = readHeader(bytes)
        const isComplete = response.status !== PARTIAL_CONTENT || bytes.length === size
        if (!isComplete && bytes.length < FIRST_REQUEST_SIZE) return null
        return {bytes, size, isComplete, isReadableInParts}
    } catch (error) {
        console.warn("Failed to request the start of the results database:", error)
        return null
    }
}

/** SQLite can't wait for a promise, so the request stops the worker until it ends. */
const requestRange = (link: string, start: number, end: number): Uint8Array => {
    const request = new XMLHttpRequest()
    request.open("GET", link, false)
    request.responseType = "arraybuffer"
    request.setRequestHeader("Range", `bytes=${start}-${end - 1}`)
    request.send()

    const {status, response} = request
    if (status !== PARTIAL_CONTENT || response.byteLength !== end - start) {
        throw new Error(`Failed to request bytes ${start} to ${end}: status ${status}`)
    }
    return new Uint8Array(response)
}

/**
 * Finds the results database of a document. A large one stays in the storage and is read
 * in parts. Any other is downloaded, and kept in the browser for the next time.
 * Returns nothing if that needs a link and there is none.
 */
export const openResultsFile = async (
    documentId: string,
    getLink: () => string | undefined
): Promise<ReadableFile | null> => {
    const store = await openStore()
    const stored: Uint8Array | undefined = await store.get(IDB_STORE_NAME, documentId)
    if (stored) return wholeFile(stored)

    const link = getLink()
    if (!link) return null

    const start = await downloadStart(link)
    if (start?.isReadableInParts && !start.isComplete) {
        return remoteFile(
            start.size,
            // A link expires, and the page then gets another.
            (from, to) => requestRange(getLink() ?? link, from, to),
            start.bytes
        )
    }

    const bytes = start?.isComplete ? start.bytes : await download(link)
    try {
        await store.put(IDB_STORE_NAME, bytes, documentId)
    } catch (error) {
        console.warn("Failed to keep the results database in the browser:", error)
    }
    return wholeFile(bytes)
}
