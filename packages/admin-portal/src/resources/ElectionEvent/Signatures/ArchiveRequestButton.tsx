// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {useTranslation} from "react-i18next"
import {useMutation} from "@apollo/client"
import {Button} from "@mui/material"
import {IPermissions} from "@/types/keycloak"
import {SIGNING_ARCHIVE_REQUEST} from "@/queries/SigningSettings"
import type {ISigningRequestListRow} from "@/lib/signing/types"
import {isArchivable, isArchived} from "./signingSettings"
import {useWriteError} from "./useSigningSettings"

/** What the archive route does to a request (sequentech/meta#15517). */
export enum ArchiveChange {
    Archive = "archive",
    Unarchive = "unarchive",
}

/** The change the button makes to `request`, or null when it can make none. */
export const archiveChangeOf = (
    request: Pick<ISigningRequestListRow, "status" | "archived_at">
): ArchiveChange | null => {
    if (!isArchivable(request)) return null
    return isArchived(request) ? ArchiveChange.Unarchive : ArchiveChange.Archive
}

export interface IArchiveRequestButtonProps {
    electionEventId: string
    request: Pick<ISigningRequestListRow, "id" | "status" | "archived_at">
}

/**
 * Archives a finished request, or brings an archived one back, for someone who
 * may cancel the event's requests; the server checks the request's Post and logs
 * the change once.
 */
export const ArchiveRequestButton: React.FC<IArchiveRequestButtonProps> = ({
    electionEventId,
    request,
}) => {
    const {t} = useTranslation()
    const writeError = useWriteError()
    const [archive, {loading}] = useMutation(SIGNING_ARCHIVE_REQUEST, {
        context: {headers: {"x-hasura-role": IPermissions.SIGNING_REQUESTS_CANCEL}},
        refetchQueries: ["GetSigningRequests"],
    })
    const change = archiveChangeOf(request)
    if (!change) return null
    const run = async (event: React.MouseEvent) => {
        // The row opens the request's panel; the button doesn't.
        event.stopPropagation()
        try {
            await archive({
                variables: {
                    election_event_id: electionEventId,
                    request_id: request.id,
                    change,
                },
            })
        } catch (error) {
            writeError(error, "signing.requests.archiveError")
        }
    }
    return (
        <Button size="small" disabled={loading} onClick={run}>
            {t(`signing.requests.${change}`)}
        </Button>
    )
}
