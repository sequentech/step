/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useLayoutEffect, useState} from "react"
import {cleanup, render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import {
    AdminContext,
    DatagridConfigurable,
    FunctionField,
    ListContextProvider,
    ResourceContextProvider,
    TextField,
    memoryStore,
    testDataProvider,
    useList,
    useStoreContext,
} from "react-admin"
import {
    attributeSource,
    carryVoterColumnSelection,
    gridKeys,
    multivaluedSource,
    omittedColumns,
    voterColumnProfile,
    voterGridKey,
    type VoterColumnProfile,
} from "./voterDefaultColumns"

// React Admin's menu links use react-hotkeys-hook, published only as an ES
// module that this Jest setup does not transform; no hotkey is under test.
jest.mock("react-hotkeys-hook", () => ({useHotkeys: () => ({current: null})}))
// React Admin's router needs the encoders that jsdom lacks.
jest.mock("react-admin", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("react-admin")
})

/**
 * The pinned react-admin's own grid, with the users table's column shapes and
 * ListUsers' wiring: the selection is carried in a layout effect and the grid
 * mounts after it. Columns: a basic field, a plain attribute, a multivalued
 * attribute the profile hides, an unrelated multivalued attribute a customized
 * realm might add, and another plain attribute.
 */
const KEY = "_sequent_backend_election_event_e1_voters"
const ATTRIBUTES = ["middleName", "termsOfService", "overseasReferences", "embassy"]
const voter = {
    id: "v1",
    username: "alice",
    attributes: {
        middleName: "Maria",
        termsOfService: ["accepted"],
        overseasReferences: ["ref-1"],
        embassy: "Tokyo",
    },
}

function VotersGrid({profile, keepOldKey}: {profile?: VoterColumnProfile; keepOldKey?: boolean}) {
    const store = useStoreContext()
    const list = useList({data: [voter]})
    const [carried, setCarried] = useState(false)
    useLayoutEffect(() => {
        carryVoterColumnSelection(store, KEY, profile)
        setCarried(true)
    }, [store, profile])
    if (profile && !carried) {
        return null
    }
    return (
        <ListContextProvider value={list}>
            <DatagridConfigurable
                preferenceKey={keepOldKey ? KEY : voterGridKey(KEY, profile)}
                omit={omittedColumns(["id"], ATTRIBUTES, profile)}
                bulkActionButtons={false}
            >
                <TextField source="id" label="Id" />
                <TextField source="username" label="Username" />
                <TextField source={attributeSource("middleName")} label="Middle name" />
                <FunctionField
                    source={multivaluedSource("termsOfService", profile)}
                    sortable={false}
                    label="Terms of service"
                    render={() => "accepted"}
                />
                <FunctionField
                    source={multivaluedSource("overseasReferences", profile)}
                    sortable={false}
                    label="Overseas references"
                    render={() => "ref-1"}
                />
                <TextField source={attributeSource("embassy")} label="Embassy" />
            </DatagridConfigurable>
        </ListContextProvider>
    )
}

const headers = async (
    initial: Record<string, unknown>,
    profile?: VoterColumnProfile,
    keepOldKey = false
): Promise<string[]> => {
    cleanup()
    render(
        <AdminContext dataProvider={testDataProvider()} store={memoryStore(initial)}>
            {/* ListUsers' <List resource="user">: the grid checks access per resource. */}
            <ResourceContextProvider value="user">
                <VotersGrid profile={profile} keepOldKey={keepOldKey} />
            </ResourceContextProvider>
        </AdminContext>
    )
    await waitFor(() => expect(screen.getAllByRole("columnheader").length).toBeGreaterThan(0))
    return screen.getAllByRole("columnheader").map((cell) => cell.textContent ?? "")
}

const old = gridKeys(KEY)
/** What an operator who opened the tab before #15530 has stored: same five columns. */
const OLD_DEFAULT = {
    [old.availableColumns]: [
        {index: "0", source: "id", label: "Id"},
        {index: "1", source: "username", label: "Username"},
        {index: "2", source: attributeSource("middleName"), label: "Middle name"},
        {index: "3", label: "Terms of service"},
        {index: "4", label: "Overseas references"},
        {index: "5", source: attributeSource("embassy"), label: "Embassy"},
    ],
    [old.omit]: ["id", ...ATTRIBUTES.map(attributeSource)],
}

const COMELEC = voterColumnProfile("comelec", true)

afterEach(cleanup)

describe("the Voters grid's columns, rendered", () => {
    it("is unchanged for any other deployment", async () => {
        expect(voterColumnProfile("", true)).toBeUndefined()
        expect(await headers({})).toEqual(["Username", "Terms of service", "Overseas references"])
    })

    it("is unchanged in Users and Roles, even where COMELEC's profile is set", async () => {
        const usersAndRoles = voterColumnProfile("comelec", false)
        expect(usersAndRoles).toBeUndefined()
        expect(await headers({}, usersAndRoles)).toEqual([
            "Username",
            "Terms of service",
            "Overseas references",
        ])
    })

    it("opens fresh on COMELEC's defaults", async () => {
        expect(await headers({}, COMELEC)).toEqual(["Middle name", "Overseas references"])
    })

    it("moves an operator with an old stored default and no selection to COMELEC's defaults", async () => {
        expect(await headers(OLD_DEFAULT, COMELEC)).toEqual(["Middle name", "Overseas references"])
    })

    it("would keep the old default under the old key, as the column count does not change", async () => {
        // The case #15530 had to handle: the pinned grid keeps stored defaults
        // while the number of columns is the same.
        expect(await headers(OLD_DEFAULT, COMELEC, true)).toEqual([
            "Username",
            "Terms of service",
            "Overseas references",
        ])
    })

    it("keeps a customized realm's other multivalued columns where they were", async () => {
        // Only the attributes COMELEC's profile names get a source; others keep
        // none, so the attribute omit list still cannot hide them.
        expect(multivaluedSource("overseasReferences", COMELEC)).toBeUndefined()
        expect(await headers({}, COMELEC)).toContain("Overseas references")
        expect(await headers({})).toContain("Overseas references")
    })

    it("keeps an operator's explicit selection, its columns in their order", async () => {
        const chosen = {...OLD_DEFAULT, [old.columns]: ["5", "1", "3"]}
        expect(await headers(chosen, COMELEC)).toEqual(["Embassy", "Username", "Terms of service"])
    })
})
