// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {ApolloClient} from "@apollo/client"
import {GetBallotStylesQuery, GetElectionEventQuery, GetElectionsQuery} from "../gql/graphql"
import {
    IBallotStyle as BallotDefinition,
    getEffectiveSupportMaterialsPolicy,
    type IElectionEventPresentation,
} from "@sequentech/ui-core"
import {GET_ELECTION_EVENT} from "../queries/GetElectionEvent"
import {GET_ELECTIONS} from "../queries/GetElections"

type Election = GetElectionsQuery["sequent_backend_election"][number]
export type BallotRecord = GetBallotStylesQuery["sequent_backend_ballot_style"][number]
export interface BallotSummary {
    id: string
    area_presentation: BallotDefinition["area_presentation"]
    election_dates: BallotDefinition["election_dates"]
}
export interface VoterFile {
    id: string
    election_id: string
    version: string
    urls: {event_url: string; election_url: string; summary_url: string; style_url: string}
    status: Election["status"]
    num_allowed_revotes: Election["num_allowed_revotes"]
    voting_channels: Election["voting_channels"]
    /** Current authoritative display cap, separate from signed ballot bytes. */
    signed_close?: {scheduled_at: string | null; timezone?: string | null} | null
}
export interface VoterFiles {
    event_id: string
    status: GetElectionEventQuery["sequent_backend_election_event"][number]["status"]
    files: VoterFile[]
}

/** Attach current dates without changing downloaded objects or signed EML. */
export const capDisplayVotingClose = (
    summary: BallotSummary,
    close: VoterFile["signed_close"]
): BallotSummary => {
    if (close === undefined) return summary
    if (close?.scheduled_at && !Number.isFinite(Date.parse(close.scheduled_at))) {
        throw new Error("Invalid voting close metadata")
    }
    return {
        ...summary,
        election_dates: {
            ...summary.election_dates,
            authoritative_close: close ?? {scheduled_at: null},
        },
    }
}

export class PublicationDownloadError extends Error {
    constructor(public status: number) {
        super("Unable to download published ballot data")
        // Preserve the custom error identity when the production bundle targets ES5.
        Object.setPrototypeOf(this, PublicationDownloadError.prototype)
    }
}

/**
 * Abort one publication object download after this long. Android may send a
 * request over mobile data when the Wi-Fi network has no internet; without a
 * deadline that request never settles and the voter sees an endless spinner.
 */
export const PUBLICATION_FETCH_TIMEOUT_MS = 15_000
/** Backoff before the single automatic retry of a failed download. */
export const PUBLICATION_RETRY_DELAY_MS = 1_000

// Network failures, timeouts and server errors are worth one automatic retry.
// Authorization failures (401/403) go through signed URL renewal instead.
const isRetryable = (error: unknown) =>
    error instanceof PublicationDownloadError && (error.status === 0 || error.status >= 500)

async function downloadPublicationJson<T>(url: string): Promise<T> {
    const controller = typeof AbortController === "function" ? new AbortController() : undefined
    const timer = setTimeout(() => controller?.abort(), PUBLICATION_FETCH_TIMEOUT_MS)
    try {
        // Race the deadline as well, in case a fetch implementation ignores abort.
        const deadline = new Promise<never>((_, reject) => {
            controller?.signal.addEventListener("abort", () =>
                reject(new PublicationDownloadError(0))
            )
        })
        let response: Response
        try {
            response = await Promise.race([
                fetch(url, {
                    credentials: "omit",
                    referrerPolicy: "no-referrer",
                    signal: controller?.signal,
                }),
                deadline,
            ])
        } catch {
            throw new PublicationDownloadError(0)
        }
        if (!response.ok) throw new PublicationDownloadError(response.status)
        try {
            return (await Promise.race([response.json(), deadline])) as T
        } catch {
            // A timeout while reading the body is a network failure; bad JSON is not.
            throw new PublicationDownloadError(controller?.signal.aborted ? 0 : response.status)
        }
    } finally {
        clearTimeout(timer)
    }
}

// Weak client ownership partitions bytes and in-flight requests across authenticated sessions.
const downloads = new WeakMap<ApolloClient, Map<string, Promise<unknown>>>()
export function fetchPublicationJson<T>(client: ApolloClient, url: string): Promise<T> {
    let cache = downloads.get(client)
    if (!cache) {
        cache = new Map()
        downloads.set(client, cache)
    }
    const existing = cache.get(url)
    if (existing) return existing as Promise<T>
    const request = (async () => {
        try {
            return await downloadPublicationJson<T>(url)
        } catch (error) {
            if (!isRetryable(error)) throw error
            await new Promise((resolve) => setTimeout(resolve, PUBLICATION_RETRY_DELAY_MS))
            return await downloadPublicationJson<T>(url)
        }
    })()
    cache.set(url, request)
    // A rejected or aborted download must never stay cached: the next call
    // (for example a "Try again" tap) has to issue a new request.
    void request.catch(() => {
        if (cache?.get(url) === request) cache.delete(url)
    })
    return request
}

export async function mapPublicationFiles<T>(
    files: VoterFile[],
    load: (file: VoterFile) => Promise<T>
): Promise<T[]> {
    const results: T[] = new Array(files.length)
    let next = 0
    await Promise.all(
        Array.from({length: Math.min(4, files.length)}, async () => {
            while (next < files.length) {
                const index = next++
                results[index] = await load(files[index])
            }
        })
    )
    return results
}

export async function loadPublicationList(
    client: ApolloClient,
    refs: VoterFiles,
    selectedElectionId?: string
) {
    const files = selectedElectionId
        ? refs.files.filter((file) => file.election_id === selectedElectionId)
        : refs.files
    const entries = await mapPublicationFiles(files, async (file) => {
        const event = await fetchPublicationJson<
            GetElectionEventQuery["sequent_backend_election_event"][number]
        >(client, file.urls.event_url)
        const election = await fetchPublicationJson<Election>(client, file.urls.election_url)
        const summary = await fetchPublicationJson<BallotSummary>(client, file.urls.summary_url)
        if (
            event.id !== refs.event_id ||
            election.election_event_id !== refs.event_id ||
            election.id !== file.election_id ||
            summary.id !== file.id
        ) {
            throw new Error("Published ballot scope mismatch")
        }
        return {
            event: {...event, status: refs.status},
            election: {
                ...election,
                status: file.status,
                num_allowed_revotes: file.num_allowed_revotes,
                voting_channels: file.voting_channels,
            },
            summary: capDisplayVotingClose(summary, file.signed_close),
        }
    })
    const selectedEvent =
        entries.find((entry) => entry.election.id === selectedElectionId)?.event ??
        entries[0]?.event
    return {
        sequent_backend_election: entries.map((entry) => entry.election),
        sequent_backend_election_event: selectedEvent
            ? [selectedEvent]
            : [{id: refs.event_id, status: refs.status, presentation: null, description: null}],
        summaries: Object.fromEntries(entries.map((entry) => [entry.election.id, entry.summary])),
    }
}

export async function loadSelectedBallot(
    client: ApolloClient,
    refs: VoterFiles,
    electionId: string
): Promise<BallotRecord> {
    const file = refs.files.find((file) => file.election_id === electionId)
    if (!file) throw new Error("Election is not authorized or published")
    const wire = await fetchPublicationJson<
        BallotRecord & {ballot_eml_prefix?: string; ballot_eml_suffix?: string}
    >(client, file.urls.style_url)
    const event = await fetchPublicationJson<{ballot_eml_presentation?: string}>(
        client,
        file.urls.event_url
    )
    const style: BallotRecord = {...wire}
    if (
        typeof wire.ballot_eml_prefix === "string" &&
        typeof wire.ballot_eml_suffix === "string" &&
        typeof event.ballot_eml_presentation === "string"
    ) {
        style.ballot_eml =
            wire.ballot_eml_prefix + event.ballot_eml_presentation + wire.ballot_eml_suffix
    }
    if (
        style.id !== file.id ||
        style.election_id !== electionId ||
        style.election_event_id !== refs.event_id ||
        typeof style.ballot_eml !== "string"
    ) {
        throw new Error("Published ballot scope mismatch")
    }
    return style
}

// Existing screens still read these GraphQL queries. Populate them from the
// publication snapshot so they do not fetch live presentation or full EML.
export function cachePublicationMetadata(
    client: ApolloClient,
    data: Awaited<ReturnType<typeof loadPublicationList>>,
    tenantId: string,
    eventId: string
) {
    client.writeQuery({
        query: GET_ELECTION_EVENT,
        variables: {tenantId, electionEventId: eventId},
        data: {sequent_backend_election_event: data.sequent_backend_election_event},
    })
    for (const election of data.sequent_backend_election) {
        client.writeQuery({
            query: GET_ELECTIONS,
            variables: {electionIds: [election.id]},
            data: {sequent_backend_election: [election]},
        })
    }
    client.writeQuery({
        query: GET_ELECTIONS,
        variables: {electionIds: data.sequent_backend_election.map((election) => election.id)},
        data: {sequent_backend_election: data.sequent_backend_election},
    })
}

/** Resolve one published policy for both the chooser gate and acknowledgement screen. */
export const getPublishedSupportMaterialsPolicy = (
    ballotPresentation: IElectionEventPresentation | undefined,
    eventPresentation: IElectionEventPresentation | null | undefined
) => getEffectiveSupportMaterialsPolicy((ballotPresentation ?? eventPresentation)?.materials)
