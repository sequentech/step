// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {BLOCK_SIZE, remoteFile} from "./remoteFile"

const setup = (blockCount: number, extraBytes = 0) => {
    const content = new Uint8Array(blockCount * BLOCK_SIZE + extraBytes)
    for (let index = 0; index < content.length; index++) content[index] = (index * 31) % 251
    const readRange = jest.fn((start: number, end: number) => content.slice(start, end))
    const file = remoteFile(content.length, readRange, content.slice(0, BLOCK_SIZE))

    const read = (position: number, length: number) => {
        const target = new Uint8Array(length)
        file.read(target, position)
        return target
    }
    const readBlock = (block: number) => read(block * BLOCK_SIZE, BLOCK_SIZE)
    const requestedBlocks = () =>
        readRange.mock.calls.map(([start, end]) => [start / BLOCK_SIZE, end / BLOCK_SIZE])

    return {content, readRange, read, readBlock, requestedBlocks}
}

test("returns the same bytes as the file, also between blocks and at its end", () => {
    const {content, read} = setup(5, 100)

    for (const [position, length] of [
        [0, 100],
        [2 * BLOCK_SIZE - 10, 20],
        [BLOCK_SIZE + 5, 3 * BLOCK_SIZE],
        [5 * BLOCK_SIZE + 40, 60],
    ]) {
        expect(read(position, length)).toEqual(content.slice(position, position + length))
    }
})

test("the bytes that are already here aren't requested again", () => {
    const {read, readBlock, readRange} = setup(100)
    readBlock(0)
    expect(readRange).not.toHaveBeenCalled()

    readBlock(50)
    readBlock(50)
    read(50 * BLOCK_SIZE + 7, 100)
    expect(readRange).toHaveBeenCalledTimes(1)
})

test("a block on its own is requested alone", () => {
    const {readBlock, requestedBlocks} = setup(100)
    readBlock(50)
    readBlock(70)

    expect(requestedBlocks()).toEqual([
        [50, 51],
        [70, 71],
    ])
})

test("the more blocks are read in a row, the more are read ahead", () => {
    const {readBlock, requestedBlocks} = setup(100)
    for (let block = 10; block < 100; block++) readBlock(block)

    expect(requestedBlocks()).toEqual([
        [10, 11],
        [11, 15],
        [15, 31],
        [31, 47],
        [47, 63],
        [63, 79],
        [79, 95],
        [95, 100],
    ])
})

test("reading ahead stops at the blocks that are already here", () => {
    const {readBlock, requestedBlocks} = setup(100)
    readBlock(13)
    readBlock(10)
    readBlock(11)

    expect(requestedBlocks()).toEqual([
        [13, 14],
        [10, 11],
        [11, 13],
    ])
})

test("the last request ends with the file", () => {
    const {content, readBlock, readRange} = setup(2, 100)
    readBlock(1)
    readBlock(1)

    expect(readRange.mock.calls).toEqual([[BLOCK_SIZE, content.length]])
})

test("keeps the blocks used last when there are too many", () => {
    const readRange = jest.fn((start: number, end: number) => new Uint8Array(end - start))
    const file = remoteFile(3000 * BLOCK_SIZE, readRange, new Uint8Array(BLOCK_SIZE))
    const useBlock = (block: number) => file.read(new Uint8Array(1), block * BLOCK_SIZE)
    // Every second block, so that none is read ahead.
    for (let block = 2; block < 3000; block += 2) {
        useBlock(block)
        useBlock(2)
    }
    readRange.mockClear()

    useBlock(2)
    useBlock(2998)
    expect(readRange).not.toHaveBeenCalled()
    useBlock(4)
    expect(readRange).toHaveBeenCalledTimes(1)
})

test("a failed request can be made again", () => {
    const {content, readBlock, readRange} = setup(10)
    readRange.mockImplementationOnce(() => {
        throw new Error("expired")
    })

    expect(() => readBlock(5)).toThrow("expired")
    expect(readBlock(5)).toEqual(content.slice(5 * BLOCK_SIZE, 6 * BLOCK_SIZE))
})
