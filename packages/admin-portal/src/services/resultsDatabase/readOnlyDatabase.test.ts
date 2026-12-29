// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {createDatabaseFile} from "@/__mocks__/resultsDatabase"
import {openReadOnlyDatabase, ReadableFile, wholeFile} from "./readOnlyDatabase"

const AREA_COUNT = 20_000

const createFile = () =>
    createDatabaseFile(`
        CREATE TABLE area (id TEXT PRIMARY KEY, name TEXT);
        WITH RECURSIVE number(value) AS
            (SELECT 1 UNION ALL SELECT value + 1 FROM number WHERE value < ${AREA_COUNT})
        INSERT INTO area SELECT 'area-' || value, 'Área número ' || value FROM number;
    `)

beforeEach(() => {
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    jest.spyOn(console, "warn").mockImplementation(() => undefined)
})

test("reads the rows of the file", async () => {
    const database = await openReadOnlyDatabase(wholeFile(await createFile()))

    expect(database.selectValue("SELECT count(*) FROM area")).toBe(AREA_COUNT)
    expect(database.selectObjects("SELECT * FROM area WHERE id = ?", ["area-7"])).toEqual([
        {id: "area-7", name: "Área número 7"},
    ])
})

test("sorts rows without writing to the file", async () => {
    const database = await openReadOnlyDatabase(wholeFile(await createFile()))
    const names = database.selectValues("SELECT name FROM area ORDER BY name DESC")

    expect(names).toHaveLength(AREA_COUNT)
    expect(names[0]).toBe("Área número 9999")
})

test("a query only reads the pages that it needs", async () => {
    const bytes = await createFile()
    const file = wholeFile(bytes)
    const read = jest.fn(file.read)
    const database = await openReadOnlyDatabase({...file, read})
    database.selectObjects("SELECT * FROM area WHERE id = ?", ["area-7"])

    const bytesRead = read.mock.calls.reduce((sum, [target]) => sum + target.length, 0)
    expect(bytesRead).toBeLessThan(bytes.length / 10)
})

test("the file can't be changed", async () => {
    const database = await openReadOnlyDatabase(wholeFile(await createFile()))

    expect(() => database.exec("DELETE FROM area")).toThrow("readonly")
    expect(database.selectValue("SELECT count(*) FROM area")).toBe(AREA_COUNT)
})

test("a query works again after a failure to read the file", async () => {
    const {size, read} = wholeFile(await createFile())
    let isReachable = true
    const file: ReadableFile = {
        size,
        read: (target, position) => {
            if (!isReachable) throw new Error("expired")
            read(target, position)
        },
    }
    const database = await openReadOnlyDatabase(file)
    const firstArea = "SELECT name FROM area WHERE id = 'area-1'"
    database.selectValue(firstArea)

    isReachable = false
    expect(() => database.selectValue("SELECT count(name) FROM area")).toThrow("disk I/O error")
    isReachable = true
    expect(database.selectValue("SELECT count(name) FROM area")).toBe(AREA_COUNT)
})

test("a file that isn't a database gives an error", async () => {
    const database = await openReadOnlyDatabase(wholeFile(new Uint8Array(5000).fill(1)))

    expect(() => database.selectValue("SELECT count(*) FROM area")).toThrow("not a database")
})
