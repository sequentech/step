// SPDX-FileCopyrightText: 2023 Félix Robles <felix@sequentech.io>
// SPDX-FileCopyrightText: 2024 Eduardo Robles <edu@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useRef} from "react"
import {FetchDocumentQuery, GetDocumentQuery, Sequent_Backend_Document} from "@/gql/graphql"
import {useQuery} from "@apollo/client"
import {FETCH_DOCUMENT} from "@/queries/FetchDocument"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {CircularProgress} from "@mui/material"
import {useGetOne} from "react-admin"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {downloadUrl} from "@sequentech/ui-core"
import {GET_DOCUMENT} from "@/queries/GetDocument"

export interface DownloadDocumentProps {
    onDownload: () => void
    fileName: string | null
    documentId: string
    electionEventId?: string
    withProgress?: boolean
    onSuccess?: () => void
}

export const DownloadDocument: React.FC<DownloadDocumentProps> = ({
    onDownload,
    fileName,
    documentId,
    electionEventId,
    withProgress,
    onSuccess,
}) => {
    const [downloaded, setDownloaded] = React.useState(false)
    const downloadStarted = useRef(false)
    // The document whose link has arrived: another one asks the server again.
    const [linkedDocumentId, setLinkedDocumentId] = React.useState<string>()
    const linkReceived = linkedDocumentId === documentId
    const {globalSettings} = useContext(SettingsContext)
    const [tenantId] = useTenantStore()

    const {data: documents} = useQuery<GetDocumentQuery>(GET_DOCUMENT, {
        variables: {
            id: documentId,
            tenantId: tenantId,
        },
        skip: !documentId || !tenantId || downloaded,
        pollInterval: globalSettings.QUERY_FAST_POLL_INTERVAL_MS,
        onError: (error: any) => {
            console.log(`error downloading doc: ${error.message}`)
        },
        onCompleted: () => {
            console.log(`success downloading doc`)
        },
    })

    const {loading, error, data} = useQuery<FetchDocumentQuery>(FETCH_DOCUMENT, {
        variables: {
            electionEventId,
            documentId,
        },
        skip: !documentId || !tenantId || downloaded,
        // Each request for a link is recorded in the electoral log. Ask the
        // server until there is one, never reusing the link of an earlier
        // download, and then read it back without asking again.
        pollInterval: linkReceived ? 0 : globalSettings.QUERY_FAST_POLL_INTERVAL_MS,
        fetchPolicy: linkReceived ? "cache-first" : "network-only",
        onCompleted: () => {
            console.log(`completed fetching document`)
        },
    })

    useEffect(() => {
        if (data?.fetchDocument?.url) {
            setLinkedDocumentId(documentId)
        }
    }, [data?.fetchDocument?.url, documentId])

    let document = documents?.sequent_backend_document?.[0]

    console.log({name: document?.name})

    useEffect(() => {
        if (
            !error &&
            data?.fetchDocument?.url &&
            !downloaded &&
            !downloadStarted.current &&
            (fileName || document)
        ) {
            downloadStarted.current = true
            onSuccess?.()
            console.log("setting downloaded true")
            setDownloaded(true)

            let name = fileName || document?.name || "file"
            console.log("calling downloadUrl")
            downloadUrl(data.fetchDocument.url, name).then(() => onDownload())
        }
    }, [
        data,
        data?.fetchDocument?.url,
        error,
        loading,
        document,
        fileName,
        downloaded,
        setDownloaded,
        onDownload,
        downloadUrl,
    ])

    return withProgress ? <CircularProgress /> : <></>
}
