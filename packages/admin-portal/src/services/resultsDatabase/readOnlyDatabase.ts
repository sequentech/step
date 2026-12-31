// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import sqlite3InitModule, {Database, SQLite3Error} from "@sqlite.org/sqlite-wasm"

export interface ReadableFile {
    size: number
    /** Fills the target with the bytes of the file that start at the position. */
    read: (target: Uint8Array, position: number) => void
}

const VFS_NAME = "readable-file"
const MAX_PATH_LENGTH = 512
const SECTOR_SIZE = 4096
const SQLITE_OK = 0
const SQLITE_IOERR = 10

export const wholeFile = (bytes: Uint8Array): ReadableFile => ({
    size: bytes.length,
    read: (target, position) => target.set(bytes.subarray(position, position + target.length)),
})

/** Whether a query failed because the file couldn't be read. */
export const isReadError = (error: unknown): boolean =>
    error instanceof Error &&
    // The lowest byte is the kind of error, and the rest its details.
    ((error as SQLite3Error).resultCode & 0xff) === SQLITE_IOERR

/** Opens a database without loading it: SQLite reads each page when a query needs it. */
export const openReadOnlyDatabase = async (file: ReadableFile): Promise<Database> => {
    const sqlite3 = await sqlite3InitModule()
    const {capi, wasm} = sqlite3
    const fileMethods = new capi.sqlite3_io_methods()
    const vfs = new capi.sqlite3_vfs()
    vfs.$iVersion = 1
    vfs.$szOsFile = new capi.sqlite3_file().structInfo.sizeof
    vfs.$mxPathname = MAX_PATH_LENGTH

    sqlite3.vfs.installVfs({
        io: {
            struct: fileMethods,
            methods: {
                xClose: () => SQLITE_OK,
                xRead: (_file, buffer, length, offset) => {
                    const position = Number(offset)
                    const available = Math.max(0, Math.min(length, file.size - position))
                    try {
                        file.read(wasm.heap8u().subarray(buffer, buffer + available), position)
                    } catch (error) {
                        console.error("Failed to read the results database:", error)
                        return capi.SQLITE_IOERR_READ
                    }
                    if (available === length) return SQLITE_OK
                    wasm.heap8u().fill(0, buffer + available, buffer + length)
                    return capi.SQLITE_IOERR_SHORT_READ
                },
                xWrite: () => capi.SQLITE_READONLY,
                xTruncate: () => capi.SQLITE_READONLY,
                xSync: () => SQLITE_OK,
                xFileSize: (_file, size) => {
                    wasm.poke64(size, file.size)
                    return SQLITE_OK
                },
                xLock: () => SQLITE_OK,
                xUnlock: () => SQLITE_OK,
                xCheckReservedLock: (_file, isReserved) => {
                    wasm.poke32(isReserved, 0)
                    return SQLITE_OK
                },
                xFileControl: () => capi.SQLITE_NOTFOUND,
                xSectorSize: () => SECTOR_SIZE,
                xDeviceCharacteristics: () => capi.SQLITE_IOCAP_IMMUTABLE,
            },
        },
        vfs: {
            struct: vfs,
            name: VFS_NAME,
            methods: {
                xOpen: (_vfs, _name, filePointer, flags, openedFlags) => {
                    const openedFile = new capi.sqlite3_file(filePointer)
                    openedFile.$pMethods = fileMethods.pointer
                    openedFile.dispose()
                    wasm.poke32(openedFlags, flags)
                    return SQLITE_OK
                },
                xAccess: (_vfs, _name, _flags, exists) => {
                    wasm.poke32(exists, 0)
                    return SQLITE_OK
                },
                xFullPathname: (_vfs, name, length, path) =>
                    wasm.cstrncpy(path, name, length) < length ? SQLITE_OK : capi.SQLITE_CANTOPEN,
            },
        },
    })

    return new sqlite3.oo1.DB({filename: "results.db", flags: "r", vfs: VFS_NAME})
}
