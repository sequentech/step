// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {memoryStore} from "react-admin"
import settingsFile from "../../../public/global-settings.json"
import {
    COMELEC_VOTER_COLUMNS,
    ELECTIONS_SOURCE,
    ID_VALIDATED_ATTRIBUTE,
    VOTER_COLUMNS_SETTING,
    isDefaultVoterListColumn,
    realmVoterColumns,
    attributeSource,
    carryVoterColumnSelection,
    gridKeys,
    multivaluedSource,
    omittedColumns,
    voterColumnProfile,
    voterGridKey,
} from "./voterDefaultColumns"

// React Admin's menu links use react-hotkeys-hook, published only as an ES
// module that this Jest setup does not transform; no hotkey is under test.
jest.mock("react-hotkeys-hook", () => ({useHotkeys: () => ({current: null})}))

const BASE = ["id", "email_verified", "email", "messaging_channel"]
const ATTRIBUTES = [
    "middleName",
    "dateOfBirth",
    "termsOfService",
    "sequent.read-only.verified-channels",
    "embassy",
]
const KEY = "_sequent_backend_election_event_e1_voters"

/** A memory store as the admin's provider leaves it once set up. */
const ready = (initial: Record<string, unknown> = {}) => {
    const store = memoryStore(initial)
    store.setup()
    return store
}

describe("which deployments get a Voters profile", () => {
    it("is COMELEC's only when the setting names it, and only on an election event's Voters tab", () => {
        expect(voterColumnProfile("comelec", true)).toBe(COMELEC_VOTER_COLUMNS)
        expect(voterColumnProfile(" comelec ", true)).toBe(COMELEC_VOTER_COLUMNS)
        expect(voterColumnProfile("comelec", false)).toBeUndefined()
        for (const setting of ["", "COMELEC", "other", undefined, null, 1, true]) {
            expect([setting, voterColumnProfile(setting, true)]).toEqual([setting, undefined])
        }
    })

    it("ships the setting empty, so the image entrypoint can fill it and nothing changes by default", () => {
        expect(settingsFile).toHaveProperty(VOTER_COLUMNS_SETTING, "")
    })
})

describe("the Voters tab's default columns", () => {
    it("under COMELEC's profile, shows middle name and date of birth and hides the voter-specific columns", () => {
        const omit = omittedColumns(BASE, ATTRIBUTES, COMELEC_VOTER_COLUMNS)
        expect(omit).not.toContain(attributeSource("middleName"))
        expect(omit).not.toContain(attributeSource("dateOfBirth"))
        expect(omit).toEqual(
            expect.arrayContaining([
                ...BASE,
                attributeSource("embassy"),
                "username",
                ELECTIONS_SOURCE,
                attributeSource("annotations"),
                attributeSource("termsOfService"),
                attributeSource("sequent.read-only.verified-channels"),
            ])
        )
        expect(new Set(omit).size).toBe(omit.length)
    })

    it("without a profile, is exactly what the table always hid", () => {
        expect(omittedColumns(BASE, ATTRIBUTES)).toEqual([
            ...BASE,
            ...ATTRIBUTES.map(attributeSource),
        ])
    })

    it("gives a source only to the multivalued columns the profile names", () => {
        expect(multivaluedSource("termsOfService", COMELEC_VOTER_COLUMNS)).toBe(
            attributeSource("termsOfService")
        )
        expect(multivaluedSource("termsOfService")).toBeUndefined()
        // Only the attributes the profile names: a customized realm's others keep none.
        expect(multivaluedSource("overseasReferences", COMELEC_VOTER_COLUMNS)).toBeUndefined()
        expect(multivaluedSource("middleName", COMELEC_VOTER_COLUMNS)).toBe(
            attributeSource("middleName")
        )
        expect(multivaluedSource(undefined, COMELEC_VOTER_COLUMNS)).toBeUndefined()
    })
})

describe("an operator's stored Voters grid", () => {
    const to = gridKeys(voterGridKey(KEY, COMELEC_VOTER_COLUMNS))
    const from = gridKeys(KEY)
    const OLD_DEFAULT = {
        [from.availableColumns]: [{index: "0", source: "username"}, {index: "1"}],
        [from.omit]: ["id", attributeSource("middleName")],
    }

    it("keeps its own key without a profile, and is not touched", () => {
        expect(voterGridKey(KEY)).toBe(KEY)
        const store = ready(OLD_DEFAULT)
        expect(carryVoterColumnSelection(store, KEY)).toBe(false)
        expect(store.getItem(from.omit)).toEqual(OLD_DEFAULT[from.omit])
        expect(store.getItem(to.version)).toBeUndefined()
    })

    it("with an old stored default and no selection, starts the profile's grid with no stored defaults", () => {
        const store = ready(OLD_DEFAULT)
        expect(carryVoterColumnSelection(store, KEY, COMELEC_VOTER_COLUMNS)).toBe(true)
        expect(store.getItem(to.columns)).toBeUndefined()
        expect(store.getItem(to.availableColumns)).toBeUndefined()
        expect(store.getItem(to.omit)).toBeUndefined()
        // Nothing is removed under the old key.
        expect(store.getItem(from.omit)).toEqual(OLD_DEFAULT[from.omit])
    })

    it("with an explicit selection, carries its indices over in the operator's order, once", () => {
        const store = ready({...OLD_DEFAULT, [from.columns]: ["3", "0", "2"]})
        expect(carryVoterColumnSelection(store, KEY, COMELEC_VOTER_COLUMNS)).toBe(true)
        expect(store.getItem(to.columns)).toEqual(["3", "0", "2"])
        expect(store.getItem(from.columns)).toEqual(["3", "0", "2"])
        // A selection made later under the profile's key is the operator's and stays.
        store.setItem(to.columns, ["1"])
        expect(carryVoterColumnSelection(store, KEY, COMELEC_VOTER_COLUMNS)).toBe(false)
        expect(store.getItem(to.columns)).toEqual(["1"])
    })

    it("only writes the Voters grid's own profile keys", () => {
        const other = gridKeys("_user_roles_voters")
        const store = ready({...OLD_DEFAULT, [other.columns]: ["0"], [other.omit]: ["id"]})
        carryVoterColumnSelection(store, KEY, COMELEC_VOTER_COLUMNS)
        expect(store.getItem(other.columns)).toEqual(["0"])
        expect(store.getItem(other.omit)).toEqual(["id"])
        expect(
            store.getItem(
                gridKeys(voterGridKey("_user_roles_voters", COMELEC_VOTER_COLUMNS)).version
            )
        ).toBeUndefined()
    })
})

describe("the Voters tab's default columns from realm annotations (meta#15619)", () => {
    const tag = {voterListColumn: "default"}
    /** COMELEC's voter profile as the admin portal receives it (first/last name mapped). */
    const COMELEC_REALM = [
        {name: "sequent.read-only.id-card-type", annotations: {inputType: "select"}},
        {name: "first_name", annotations: {...tag, "html-attribute:autocomplete": "given-name"}},
        {name: "last_name", annotations: tag},
        {name: "middleName", annotations: {...tag, inputHelperTextAfter: "note"}},
        {name: "username", annotations: {hidden: "true"}},
        {name: "sequent.read-only.mobile-number", annotations: {}},
        {name: "sequent.read-only.verified-channels", annotations: {}, multivalued: true},
        {name: "email", annotations: {}},
        {name: "dateOfBirth", annotations: {...tag, inputType: "html5-date"}},
        {name: "embassy", annotations: {}},
        {name: ID_VALIDATED_ATTRIBUTE, annotations: {}},
        {name: "authorized-election-ids", annotations: {}, multivalued: true},
        {name: "termsOfService", annotations: null, multivalued: true},
    ]
    /** The attribute columns ListUsers renders as `attributes[...]` (not basic info). */
    const attributeColumns = COMELEC_REALM.map((a) => a.name).filter(
        (name) => !["first_name", "last_name", "email", "username"].includes(name)
    )

    it("reads the annotation, case- and space-insensitively, and nothing else", () => {
        expect(isDefaultVoterListColumn({annotations: tag})).toBe(true)
        expect(isDefaultVoterListColumn({annotations: {voterListColumn: " Default "}})).toBe(true)
        for (const annotations of [
            undefined,
            null,
            {},
            {voterListColumn: "no"},
            {voterListColumn: true},
        ]) {
            expect(isDefaultVoterListColumn({annotations})).toBe(false)
        }
    })

    it("without any annotation, there is no realm profile and the table keeps its defaults", () => {
        const plain = COMELEC_REALM.map(({annotations, ...rest}) => ({...rest, annotations: {}}))
        expect(realmVoterColumns(plain, true)).toBeUndefined()
        expect(realmVoterColumns(undefined, true)).toBeUndefined()
        expect(omittedColumns(BASE, attributeColumns, realmVoterColumns(plain, true))).toEqual([
            ...BASE,
            ...attributeColumns.map(attributeSource),
        ])
    })

    it("only on an election event's Voters tab", () => {
        expect(realmVoterColumns(COMELEC_REALM, false)).toBeUndefined()
    })

    it("shows exactly the annotated attributes plus the fixed columns", () => {
        const profile = realmVoterColumns(COMELEC_REALM, true)!
        expect(profile).toBeDefined()
        const omit = omittedColumns(BASE, attributeColumns, profile)
        // Shown: the annotated ones, ID validated?, and username.
        for (const source of [
            "first_name",
            "last_name",
            "username",
            attributeSource("middleName"),
            attributeSource("dateOfBirth"),
            attributeSource(ID_VALIDATED_ATTRIBUTE),
        ]) {
            expect([source, omit.includes(source)]).toEqual([source, false])
        }
        // Hidden, still in Columns: every other attribute and voter-specific column.
        expect(omit).toEqual(
            expect.arrayContaining([
                ...BASE,
                attributeSource("sequent.read-only.id-card-type"),
                attributeSource("sequent.read-only.mobile-number"),
                attributeSource("sequent.read-only.verified-channels"),
                attributeSource("embassy"),
                attributeSource("termsOfService"),
                ELECTIONS_SOURCE,
                attributeSource("voted-channel"),
                attributeSource("disable-comment"),
                attributeSource("support-materials-acknowledged"),
            ])
        )
        // Enabled, Area, Voted and Actions have no omittable source here.
        for (const fixed of ["enabled", "has_voted", "actions"]) {
            expect(omit).not.toContain(fixed)
        }
        expect(new Set(omit).size).toBe(omit.length)
        // Multivalued columns get a source so they can be hidden by default.
        expect(multivaluedSource("termsOfService", profile)).toBe(attributeSource("termsOfService"))
    })

    it("hides first and last name when the realm does not annotate them", () => {
        const onlyMiddle = COMELEC_REALM.map((a) =>
            a.name === "middleName" ? a : {...a, annotations: {}}
        )
        const omit = omittedColumns(BASE, attributeColumns, realmVoterColumns(onlyMiddle, true))
        expect(omit).toEqual(expect.arrayContaining(["first_name", "last_name"]))
        expect(omit).not.toContain(attributeSource("middleName"))
        expect(omit).not.toContain("username")
    })

    it("keeps Elections when the realm annotates it", () => {
        const withElections = COMELEC_REALM.map((a) =>
            a.name === "authorized-election-ids" ? {...a, annotations: tag} : a
        )
        const omit = omittedColumns(BASE, attributeColumns, realmVoterColumns(withElections, true))
        expect(omit).not.toContain(ELECTIONS_SOURCE)
    })

    it("uses a grid key per annotated set, and carries an operator's selection to it", () => {
        const a = realmVoterColumns(COMELEC_REALM, true)!
        const b = realmVoterColumns([...COMELEC_REALM].reverse(), true)!
        const other = realmVoterColumns(
            COMELEC_REALM.map((x) => (x.name === "embassy" ? {...x, annotations: tag} : x)),
            true
        )!
        expect(voterGridKey(KEY, a)).toBe(voterGridKey(KEY, b))
        expect(voterGridKey(KEY, a)).not.toBe(voterGridKey(KEY, other))
        expect(voterGridKey(KEY, a)).not.toBe(KEY)
        const store = ready({[gridKeys(KEY).columns]: ["2", "0"]})
        expect(carryVoterColumnSelection(store, KEY, a)).toBe(true)
        expect(store.getItem(gridKeys(voterGridKey(KEY, a)).columns)).toEqual(["2", "0"])
    })
})
