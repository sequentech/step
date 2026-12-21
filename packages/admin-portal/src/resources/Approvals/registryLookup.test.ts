// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {DataProvider} from "react-admin"
import {
    ERegistryLookup,
    EVENT_SCOPE,
    findRegistryVoters,
    lookupStatus,
    registryScopes,
    uniqueVoters,
} from "./registryLookup"

const ELECTIONS = [
    {id: "election-a", external_id: " POST-A ", permission_label: "post-a"},
    {id: "election-a2", external_id: null, permission_label: "post-a"},
    {id: "election-b", external_id: "POST-B", permission_label: "post-b"},
    {id: "election-free", external_id: "FREE", permission_label: null},
]

describe("registryScopes", () => {
    it("keeps the event-wide lookup for a user without permission labels", () => {
        expect(registryScopes([], "post-a", ELECTIONS)).toEqual([EVENT_SCOPE])
        expect(registryScopes([], "post-a", [])).toEqual([EVENT_SCOPE])
    })

    it("scopes a labeled user to each election of the Post with its voters' alias", () => {
        expect(registryScopes(["post-a", "post-b"], "post-a", ELECTIONS)).toEqual([
            {election_id: "election-a", authorized_to_election_alias: "POST-A"},
            {election_id: "election-a2", authorized_to_election_alias: "election-a2"},
        ])
    })

    it("has no scope when the user's labels don't reach the Post", () => {
        expect(registryScopes(["post-b"], "post-a", ELECTIONS)).toEqual([])
        expect(registryScopes(["post-a"], "post-c", ELECTIONS)).toEqual([])
    })

    it("reaches the unlabeled elections for an enrollment without a Post label", () => {
        expect(registryScopes(["post-b"], null, ELECTIONS)).toEqual([
            {election_id: "election-free", authorized_to_election_alias: "FREE"},
        ])
    })
})

describe("uniqueVoters", () => {
    it("keeps each voter once, in the order found, and drops voters without an id", () => {
        expect(
            uniqueVoters([
                {id: "v1", username: "one"},
                {id: "v2", username: "two"},
                {id: "v1", username: "one again"},
                {id: "", username: "nobody"},
            ])
        ).toEqual([
            {id: "v1", username: "one"},
            {id: "v2", username: "two"},
        ])
    })
})

describe("findRegistryVoters", () => {
    const provider = (getList: jest.Mock) => ({getList}) as unknown as DataProvider

    it("asks once per scope and filter, and merges the voters found", async () => {
        const getList = jest.fn(async (_resource: string, {filter}) => ({
            data:
                filter.election_id === "election-a"
                    ? [{id: "v1"}, {id: "v2"}]
                    : [{id: "v2"}, {id: "v3"}],
            total: 2,
        }))
        const voters = await findRegistryVoters(provider(getList), {
            tenantId: "tenant",
            electionEventId: "event",
            scopes: [
                {election_id: "election-a", authorized_to_election_alias: "POST-A"},
                {election_id: "election-a2", authorized_to_election_alias: "election-a2"},
            ],
            filters: [{first_name: {IsLike: "Juan"}}, {last_name: {IsLike: "Cruz"}}],
            perPage: 10,
        })
        expect(voters.map((voter) => voter.id)).toEqual(["v1", "v2", "v3"])
        expect(getList).toHaveBeenCalledTimes(4)
        expect(getList).toHaveBeenCalledWith("user", {
            filter: {
                tenant_id: "tenant",
                election_event_id: "event",
                first_name: {IsLike: "Juan"},
                election_id: "election-a",
                authorized_to_election_alias: "POST-A",
            },
            pagination: {page: 1, perPage: 10},
            sort: {field: "id", order: "ASC"},
        })
    })

    it("keeps each filter to the first perPage voters of all the scopes, as one call would", async () => {
        const getList = jest.fn(async (_resource: string, {filter}) => ({
            data:
                filter.election_id === "election-a"
                    ? [{id: "v1"}, {id: "v3"}]
                    : filter.election_id === "election-b"
                      ? [{id: "v2"}, {id: "v4"}]
                      : [],
            total: 2,
        }))
        const voters = await findRegistryVoters(provider(getList), {
            tenantId: "tenant",
            electionEventId: "event",
            scopes: [
                {election_id: "election-a", authorized_to_election_alias: "POST-A"},
                {election_id: "election-b", authorized_to_election_alias: "POST-B"},
            ],
            filters: [{last_name: {IsLike: "Cruz"}}],
            perPage: 2,
        })
        expect(voters.map((voter) => voter.id)).toEqual(["v1", "v2"])
    })

    it("sends the event-wide filter unchanged for the event scope", async () => {
        const getList = jest.fn(async () => ({data: [], total: 0}))
        await findRegistryVoters(provider(getList), {
            tenantId: "tenant",
            electionEventId: "event",
            scopes: [EVENT_SCOPE],
            filters: [{user_ids: ["v1"]}],
            perPage: 1,
        })
        expect(getList).toHaveBeenCalledWith("user", {
            filter: {tenant_id: "tenant", election_event_id: "event", user_ids: ["v1"]},
            pagination: {page: 1, perPage: 1},
            sort: {field: "id", order: "ASC"},
        })
    })

    it("fails when a lookup fails", async () => {
        const getList = jest.fn(async () => {
            throw new Error("refused")
        })
        await expect(
            findRegistryVoters(provider(getList), {
                tenantId: "tenant",
                electionEventId: "event",
                scopes: [EVENT_SCOPE],
                filters: [{}],
                perPage: 1,
            })
        ).rejects.toThrow("refused")
    })
})

describe("lookupStatus", () => {
    const idle = {isError: false, isLoading: false}

    it("is the registry's while it can't be searched", () => {
        expect(lookupStatus(ERegistryLookup.LOADING, idle)).toBe(ERegistryLookup.LOADING)
        expect(lookupStatus(ERegistryLookup.FAILED, idle)).toBe(ERegistryLookup.FAILED)
        expect(lookupStatus(ERegistryLookup.OUT_OF_REACH, {isError: true, isLoading: false})).toBe(
            ERegistryLookup.OUT_OF_REACH
        )
    })

    it("is the lookup's once the registry can be searched", () => {
        expect(lookupStatus(ERegistryLookup.DONE, idle)).toBe(ERegistryLookup.DONE)
        expect(lookupStatus(ERegistryLookup.DONE, {isError: false, isLoading: true})).toBe(
            ERegistryLookup.LOADING
        )
        expect(lookupStatus(ERegistryLookup.DONE, {isError: true, isLoading: false})).toBe(
            ERegistryLookup.FAILED
        )
    })
})
