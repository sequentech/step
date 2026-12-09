// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {useCallback, useContext, useEffect, useRef, useState} from "react"
import {useMutation} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {IPermissions} from "@/types/keycloak"
import {AuthContext} from "@/providers/AuthContextProvider"
import {REQUEST_SERVER_CUSTODY} from "@/queries/RequestServerCustody"
import {
    EServerCustodyFailure,
    EServerCustodyPhase,
    ETrusteeKeysUploadOrigin,
    resolveCustodyFile,
    SERVER_CUSTODY_TIMEOUT_MS,
    ServerCustodyError,
    type IServerCustodyInput,
    type IServerCustodyReply,
    type IServerCustodyScope,
    type ITrusteeKeysStepUp,
} from "@/services/serverCustody"
import {serverCustodyRequestError} from "@/services/serverCustodyErrors"
import {
    forgetTrusteeKeysUpload,
    saveTrusteeKeysUpload,
    takeTrusteeKeysUpload,
    trusteeKeysReturnUri,
    trusteeKeysUploadStorage,
    trusteeKeysUploadTarget,
} from "@/services/trusteeKeysStepUp"

/** An upload, with the scope it was made or saved for. */
interface IScopedUpload {
    scopeId: string
    text: string
}

export const useServerCustodyProof = (scope: IServerCustodyScope) => {
    const {t} = useTranslation()
    const {hasFreshTrusteeKeysStepUp, spendTrusteeKeysStepUp, reauthForTrusteeKeys} =
        useContext(AuthContext)
    const [request] = useMutation<
        {request_server_custody: IServerCustodyReply},
        {object: IServerCustodyInput}
    >(REQUEST_SERVER_CUSTODY)
    const [phase, setPhase] = useState(EServerCustodyPhase.Idle)
    const [savedUpload, setSavedUpload] = useState<IScopedUpload | null>(null)
    const lastUpload = useRef<IScopedUpload | null>(null)
    const controller = useRef<AbortController | null>(null)
    const {election_event_id, keys_ceremony_id, tally_session_id} = scope
    const scopeId = `${election_event_id}:${keys_ceremony_id ?? ""}:${tally_session_id ?? ""}`
    const activeScope = useRef<string | null>(scopeId)
    useEffect(() => {
        activeScope.current = scopeId
        return () => {
            activeScope.current = null
            controller.current?.abort()
        }
    }, [scopeId])
    // An upload saved before the sign-in is taken once, when its scope is known.
    useEffect(() => {
        const upload = takeTrusteeKeysUpload(
            trusteeKeysUploadStorage(),
            {election_event_id, keys_ceremony_id, tally_session_id},
            Date.now()
        )
        if (upload !== null) setSavedUpload({scopeId, text: upload})
    }, [election_event_id, keys_ceremony_id, tally_session_id, scopeId])

    const signIn = useCallback(
        async (text: string) => {
            const uploadScope = {election_event_id, keys_ceremony_id, tally_session_id}
            const target = trusteeKeysUploadTarget(uploadScope)
            const storage = trusteeKeysUploadStorage()
            if (!target || !saveTrusteeKeysUpload(storage, uploadScope, text, Date.now())) {
                throw new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
            }
            setPhase(EServerCustodyPhase.SigningIn)
            try {
                await reauthForTrusteeKeys(
                    trusteeKeysReturnUri(window.location.href, target.screen)
                )
            } catch {
                forgetTrusteeKeysUpload(storage, uploadScope)
                setPhase(EServerCustodyPhase.Idle)
                throw new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
            }
        },
        [election_event_id, keys_ceremony_id, tally_session_id, reauthForTrusteeKeys]
    )

    const resolve = useCallback(
        async (text: string, origin = ETrusteeKeysUploadOrigin.Member) => {
            if (activeScope.current !== scopeId) {
                throw new ServerCustodyError(EServerCustodyFailure.Cancelled)
            }
            setSavedUpload(null)
            lastUpload.current = {scopeId, text}
            controller.current?.abort()
            const current = new AbortController()
            controller.current = current
            setPhase(EServerCustodyPhase.Waiting)
            const deadline = setTimeout(
                () => current.abort(new ServerCustodyError(EServerCustodyFailure.Unavailable)),
                SERVER_CUSTODY_TIMEOUT_MS
            )
            const stepUp: ITrusteeKeysStepUp = {
                origin,
                isFresh: hasFreshTrusteeKeysStepUp,
                spend: spendTrusteeKeysStepUp,
                start: signIn,
            }
            try {
                return await resolveCustodyFile(
                    text,
                    {election_event_id, keys_ceremony_id, tally_session_id},
                    async (object) => {
                        const reply = await request({
                            variables: {object},
                            context: {
                                headers: {"x-hasura-role": IPermissions.TRUSTEE_CEREMONY},
                                fetchOptions: {signal: current.signal},
                            },
                        }).catch((error: unknown) => {
                            throw serverCustodyRequestError(error)
                        })
                        if (reply.errors?.length) {
                            throw serverCustodyRequestError({graphQLErrors: reply.errors})
                        }
                        if (!reply.data?.request_server_custody) {
                            throw new ServerCustodyError(EServerCustodyFailure.InvalidReply)
                        }
                        return reply.data.request_server_custody
                    },
                    undefined,
                    undefined,
                    current.signal,
                    stepUp
                )
            } catch (error) {
                let failure = new ServerCustodyError(EServerCustodyFailure.Unavailable)
                if (current.signal.aborted) {
                    failure =
                        current.signal.reason instanceof ServerCustodyError
                            ? current.signal.reason
                            : new ServerCustodyError(EServerCustodyFailure.Cancelled)
                } else if (error instanceof ServerCustodyError) {
                    failure = error
                }
                failure.message = t(`keysGeneration.serverCustody.${failure.reason}`, {
                    error: failure.detail,
                })
                throw failure
            } finally {
                clearTimeout(deadline)
                if (controller.current === current) {
                    setPhase((previous) =>
                        previous === EServerCustodyPhase.Waiting
                            ? EServerCustodyPhase.Idle
                            : previous
                    )
                }
            }
        },
        [
            request,
            election_event_id,
            keys_ceremony_id,
            tally_session_id,
            scopeId,
            hasFreshTrusteeKeysStepUp,
            spendTrusteeKeysStepUp,
            signIn,
            t,
        ]
    )

    /** Signs in again for the last upload, which then resumes on return. */
    const signInAgain = useCallback(async () => {
        const last = lastUpload.current
        if (last?.scopeId !== scopeId) {
            throw new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
        }
        try {
            await signIn(last.text)
        } catch (error) {
            const failure =
                error instanceof ServerCustodyError
                    ? error
                    : new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
            failure.message = t(`keysGeneration.serverCustody.${failure.reason}`, {
                error: failure.detail,
            })
            throw failure
        }
    }, [signIn, scopeId, t])

    return {
        resolve,
        phase,
        savedUpload: savedUpload?.scopeId === scopeId ? savedUpload.text : null,
        signInAgain,
    }
}
