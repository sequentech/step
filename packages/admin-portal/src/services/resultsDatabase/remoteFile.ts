// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ReadableFile} from "./readOnlyDatabase"

/** Returns the bytes from the start up to the end, not included. */
export type ReadRange = (start: number, end: number) => Uint8Array

export const BLOCK_SIZE = 128 * 1024
const MAX_BLOCKS_PER_REQUEST = 16
const MAX_BLOCKS_IN_MEMORY = 512
const READ_AHEAD_FACTOR = 3

/**
 * A file read in blocks when they are needed. The rows of a table are in neighbouring
 * blocks, so the more blocks have been read in a row, the more are read ahead.
 */
export const remoteFile = (
    size: number,
    readRange: ReadRange,
    firstBytes: Uint8Array
): ReadableFile => {
    const blockCount = Math.ceil(size / BLOCK_SIZE)
    const blocks = new Map<number, Uint8Array>()

    const keepBlocks = (bytes: Uint8Array, first: number) => {
        for (let start = 0; start < bytes.length; start += BLOCK_SIZE) {
            blocks.set(first + start / BLOCK_SIZE, bytes.slice(start, start + BLOCK_SIZE))
        }
    }

    const load = (first: number) => {
        let readInARow = 0
        while (readInARow < MAX_BLOCKS_PER_REQUEST && blocks.has(first - readInARow - 1)) {
            readInARow++
        }
        const wanted = Math.min(1 + READ_AHEAD_FACTOR * readInARow, MAX_BLOCKS_PER_REQUEST)
        let end = first + 1
        while (end < first + wanted && end < blockCount && !blocks.has(end)) end++

        keepBlocks(readRange(first * BLOCK_SIZE, Math.min(end * BLOCK_SIZE, size)), first)
        const leastUsed = Array.from(blocks.keys())
        leastUsed
            .slice(0, Math.max(0, blocks.size - MAX_BLOCKS_IN_MEMORY))
            .forEach((block) => blocks.delete(block))
    }

    const getBlock = (block: number): Uint8Array => {
        if (!blocks.has(block)) load(block)
        const bytes = blocks.get(block)!
        // The last blocks of the map are those used last.
        blocks.delete(block)
        blocks.set(block, bytes)
        return bytes
    }

    keepBlocks(firstBytes, 0)

    return {
        size,
        read: (target, position) => {
            let done = 0
            while (done < target.length) {
                const block = Math.floor((position + done) / BLOCK_SIZE)
                const start = position + done - block * BLOCK_SIZE
                const part = getBlock(block).subarray(start, start + target.length - done)
                target.set(part, done)
                done += part.length
            }
        },
    }
}
