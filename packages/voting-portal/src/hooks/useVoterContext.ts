// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {useContext, useEffect, useState, useRef, useCallback} from "react"
import {useApolloClient, useQuery} from "@apollo/client/react"
import {useParams} from "react-router-dom"
import {SettingsContext} from "../providers/SettingsContextProvider"
import {GET_VOTER_STATUS} from "../queries/GetVoterStatus"
import {GetBallotStylesQuery, GetCastVotesQuery} from "../gql/graphql"
import {
    cachePublicationMetadata,
    loadPublicationList,
    loadSelectedBallot,
    PublicationDownloadError,
} from "../services/PublishedBallots"

type Loaded = Awaited<ReturnType<typeof loadPublicationList>> &
    GetBallotStylesQuery &
    GetCastVotesQuery

export function useVoterContext(selectedElectionId?: string) {
    const {tenantId, eventId} = useParams<{tenantId: string; eventId: string}>()
    const {globalSettings} = useContext(SettingsContext)
    const client = useApolloClient()
    // Apollo owns live references/status; the download cache owns immutable JSON.
    // Local state only tracks completion of the selected publication load.
    const result = useQuery(GET_VOTER_STATUS, {
        variables: {electionEventId: eventId || ""},
        skip: globalSettings.DISABLE_AUTH || !tenantId || !eventId,
    })
    const [loaded, setLoaded] = useState<{
        source: typeof result.data
        selection?: string
        data: Loaded
    }>()
    const renewed = useRef(false)
    const [retryCount, setRetryCount] = useState(0)
    const [retrying, setRetrying] = useState(false)
    useEffect(() => {
        renewed.current = false
    }, [client, tenantId, eventId, selectedElectionId, retryCount])
    const [downloadError, setDownloadError] = useState<Error>()
    const retry = useCallback(async () => {
        setRetrying(true)
        setDownloadError(undefined)
        setLoaded(undefined)
        // Failed downloads were already evicted from the publication cache,
        // so the load below refetches them and reuses successful objects.
        try {
            // A failed object download can reuse the authorized metadata.
            // Expired URLs still use the bounded renewal below.
            if (result.error || !result.data) await result.refetch()
        } catch {
            // useQuery exposes request failures through result.error.
        } finally {
            setRetrying(false)
            // An explicit retry must restart failed downloads even when the
            // authorized metadata has not changed.
            setRetryCount((count) => count + 1)
        }
    }, [result.refetch, result.error, result.data])
    useEffect(() => {
        if (
            !result.data ||
            result.error ||
            retrying ||
            globalSettings.DISABLE_AUTH ||
            !tenantId ||
            !eventId
        )
            return
        let active = true
        setDownloadError(undefined)
        const load = async () => {
            let response: typeof result.data | undefined = result.data
            for (let attempt = 0; attempt < 2; attempt++) {
                try {
                    if (!response) return
                    const refs = response.get_ballot_files_urls
                    if (refs.event_id !== eventId) throw new Error("Published event scope mismatch")
                    const list = await loadPublicationList(client, refs, selectedElectionId)
                    const styles = selectedElectionId
                        ? [await loadSelectedBallot(client, refs, selectedElectionId)]
                        : []
                    if (!active) return
                    cachePublicationMetadata(client, list, tenantId, eventId)
                    setLoaded({
                        source: response,
                        selection: selectedElectionId,
                        data: {
                            ...list,
                            sequent_backend_ballot_style: styles,
                            cast_votes: response.cast_votes,
                        },
                    })
                    return
                } catch (error) {
                    if (!active) return
                    if (
                        !renewed.current &&
                        attempt === 0 &&
                        error instanceof PublicationDownloadError &&
                        [401, 403].includes(error.status)
                    ) {
                        renewed.current = true
                        response = (await result.refetch()).data
                    } else {
                        throw error
                    }
                }
            }
        }
        void load().catch(() => {
            if (active) setDownloadError(new Error("Unable to load published ballot data"))
        })
        return () => {
            active = false
        }
    }, [
        client,
        result.data,
        result.error,
        retryCount,
        retrying,
        selectedElectionId,
        tenantId,
        eventId,
        globalSettings.DISABLE_AUTH,
    ])
    const data =
        loaded?.source === result.data && loaded?.selection === selectedElectionId
            ? loaded?.data
            : undefined
    return {
        data,
        summaries: data?.summaries,
        error: result.error ?? downloadError,
        loading:
            !globalSettings.DISABLE_AUTH &&
            (retrying ||
                (!result.error && !downloadError && (result.loading || (!!result.data && !data)))),
        retry,
        refetch: result.refetch,
    }
}
