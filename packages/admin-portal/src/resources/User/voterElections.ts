// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Which Elections a voter is authorized for, as the Voters list shows them.
 *
 * A voter's `authorized-election-ids` attribute holds Election keys: the
 * Election's external ID, or its ID when it has none. This is the key the
 * Keycloak mapper, the tally census and election-scoped voter queries use
 * (`authorization_alias` in windmill). Null values are skipped. A voter left
 * with no value (no attribute, an empty one or only nulls) is authorized for
 * every Election of their Area.
 */

export const AUTHORIZED_ELECTION_IDS = "authorized-election-ids"
export const AREA_ID = "area-id"

const UUID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

export interface IElectionKeySource {
    id: string
    external_id?: string | null
}

export interface IAreaContestElection {
    area_id?: string | null
    contest?: {
        election_id?: string | null
    } | null
}

export interface IAreaElections {
    sequent_backend_area_contest?: IAreaContestElection[] | null
    sequent_backend_election?: IElectionKeySource[] | null
}

export interface IVoterElectionsSource {
    attributes?: {[key: string]: any} | null
    area?: {id?: string | null} | null
}

/** The `authorized-election-ids` value that authorizes a voter for an Election. */
export const electionAuthorizationKey = (election: IElectionKeySource): string =>
    election.external_id ? election.external_id : election.id

/** Whether a key can be an Election ID (the ID column only accepts UUIDs). */
export const isElectionIdKey = (key: string): boolean => UUID_PATTERN.test(key)

const attributeValues = (value: unknown): unknown[] =>
    value === undefined ? [] : Array.isArray(value) ? value : [value]

/**
 * The Election keys listed in the attribute, or `null` when the voter isn't
 * restricted: the attribute is missing or empty, or holds only nulls.
 */
export const listedElectionKeys = (value: unknown): string[] | null => {
    const values = attributeValues(value).filter((item) => item !== null)
    if (values.length === 0) {
        return null
    }
    const keys = values.map((item) => String(item)).filter((key) => key.length > 0)
    return Array.from(new Set(keys))
}

/** The ID of the voter's Area, from the resolved Area or the raw attribute. */
export const voterAreaId = (voter: IVoterElectionsSource): string | null => {
    const fromAttribute = attributeValues(voter.attributes?.[AREA_ID]).find(
        (item) => typeof item === "string" && item.length > 0
    ) as string | undefined
    return voter.area?.id || fromAttribute || null
}

/** The distinct Areas of the voters on a page. */
export const voterAreaIds = (voters: IVoterElectionsSource[]): string[] =>
    Array.from(
        new Set(voters.map(voterAreaId).filter((areaId): areaId is string => areaId !== null))
    ).sort()

/** Election keys per Area, from the Elections of each Area's Contests. */
export const electionKeysByArea = (data?: IAreaElections | null): Record<string, string[]> => {
    const keyByElectionId = new Map(
        (data?.sequent_backend_election ?? []).map((election) => [
            election.id,
            electionAuthorizationKey(election),
        ])
    )
    const keysByArea: Record<string, string[]> = {}
    for (const row of data?.sequent_backend_area_contest ?? []) {
        const key = keyByElectionId.get(row.contest?.election_id ?? "")
        if (!row.area_id || !key) {
            continue
        }
        const keys = keysByArea[row.area_id] ?? (keysByArea[row.area_id] = [])
        if (!keys.includes(key)) {
            keys.push(key)
        }
    }
    return keysByArea
}

/** The state of the lookup of the Areas' Elections. */
export interface IAreaElectionsLookup {
    data?: IAreaElections
    loading: boolean
    error?: unknown
}

/**
 * Whether the voter's Elections can be shown. Only a voter who isn't restricted
 * and has an Area depends on the lookup, so that an Election list that is still
 * loading or that failed doesn't look like an empty one.
 */
export const voterElectionsStatus = (
    voter: IVoterElectionsSource,
    lookup: IAreaElectionsLookup
): "loading" | "error" | "ready" => {
    const listed = listedElectionKeys(voter.attributes?.[AUTHORIZED_ELECTION_IDS])
    if (listed !== null || voterAreaId(voter) === null) {
        return "ready"
    }
    if (lookup.error) {
        return "error"
    }
    return lookup.data ? "ready" : "loading"
}

/**
 * The keys of the Elections the voter is authorized for: the listed ones, or
 * every Election of the voter's Area when the voter isn't restricted.
 */
export const voterElectionKeys = (
    voter: IVoterElectionsSource,
    keysByArea: Record<string, string[]>
): string[] => {
    const listed = listedElectionKeys(voter.attributes?.[AUTHORIZED_ELECTION_IDS])
    if (listed !== null) {
        return listed
    }
    const areaId = voterAreaId(voter)
    return areaId ? (keysByArea[areaId] ?? []) : []
}
