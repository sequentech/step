// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext} from "react"
import {useTranslation} from "react-i18next"
import {Alert, Button, Stack} from "@mui/material"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useOptionalSigningRequest} from "@/hooks/useSignedAction"
import type {ISigningRequestContext} from "@/components/signing/SigningProvider"
import type {IWaitingSigningRequest} from "@/lib/signing/types"
import {useListedSignPermissions, useWaitingSigningRequests} from "./useSigningSettings"

const isOpen = (request: IWaitingSigningRequest, now: Date) =>
    !request.expires_at || Date.parse(request.expires_at) > now.getTime()

/**
 * On a Post's page: its requests waiting for signatures that the signed-in
 * user may sign, each with a button that opens its signing panel. The same
 * requests as "Waiting for my signature", kept to this Post, so an official
 * working on their Post sees what waits for them there.
 */
export const WaitingForThisPost: React.FC<{electionEventId: string; electionId: string}> = ({
    electionEventId,
    electionId,
}) => {
    const roles = useListedSignPermissions()
    const signing = useOptionalSigningRequest()
    return roles.length && signing ? (
        <WaitingNotices
            electionEventId={electionEventId}
            electionId={electionId}
            signing={signing}
        />
    ) : null
}

const WaitingNotices: React.FC<{
    electionEventId: string
    electionId: string
    signing: ISigningRequestContext
}> = ({electionEventId, electionId, signing}) => {
    const {t} = useTranslation()
    const {userId} = useContext(AuthContext)
    const {requests, reload} = useWaitingSigningRequests(electionEventId)
    const now = new Date()
    const shown = (requests ?? []).filter(
        (request) => request.election_id === electionId && isOpen(request, now)
    )
    if (!shown.length) return null
    const signedByMe = (request: IWaitingSigningRequest) =>
        request.approvals.some((approval) => approval.user_id === userId)

    return (
        <Stack sx={{gap: 1, mb: 2}} data-testid="waiting-for-this-post">
            {shown.map((request) => (
                <Alert
                    key={request.id}
                    severity="warning"
                    data-request={request.id}
                    action={
                        <Button
                            color="inherit"
                            size="small"
                            onClick={() =>
                                signing.open(request.id, {
                                    sign: !signedByMe(request),
                                    eventId: electionEventId,
                                    electionId,
                                    onChange: reload,
                                })
                            }
                        >
                            {t("signing.waiting.open")}
                        </Button>
                    }
                >
                    {t(
                        signedByMe(request)
                            ? "signing.waiting.postNoticeSigned"
                            : "signing.waiting.postNotice",
                        {
                            action: t(`signing.actions.${request.action}.short`),
                            count: request.approvals.length,
                            total: request.required,
                            code: request.code,
                        }
                    )}
                </Alert>
            ))}
        </Stack>
    )
}
