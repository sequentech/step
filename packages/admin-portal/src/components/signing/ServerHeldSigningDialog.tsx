// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useId, useRef, useState} from "react"
import {useTranslation} from "react-i18next"
import {
    Alert,
    Button,
    CircularProgress,
    Dialog,
    DialogActions,
    DialogContent,
    DialogTitle,
    Stack,
    Typography,
} from "@mui/material"
import CheckCircleIcon from "@mui/icons-material/CheckCircle"
import DrawIcon from "@mui/icons-material/Draw"
import {AuthContext} from "@/providers/AuthContextProvider"
import {
    SigningApiError,
    SigningApiErrorKind,
    validatePanel,
    type ISigningApi,
    type ISigningPanelData,
} from "@/lib/signing/api"
import {documentKindOf, pendingSigners, signerName} from "@/lib/signing/request"
import {
    CertificateCheckId,
    DocumentKind,
    type IApproveSigningRequestOutput,
} from "@/lib/signing/types"
import {
    ServerHeldSigningAttempt,
    forgetServerHeldSigningResume,
    saveServerHeldSigningResume,
    serverHeldSigningStorage,
    type IServerHeldSigningResume,
    type ServerHeldSigningStorage,
} from "@/services/serverHeldSigningStepUp"
import {CheckStep, closedOf, type IClosed} from "./SigningDialog"
import {actionObject, formatList, requestTitle, useSigningFormat} from "./format"
import {useSignedView} from "./useSignedView"

enum Phase {
    Review = "review",
    SigningIn = "signing-in",
    Signing = "signing",
}

/** Translation keys of the refusals this dialog explains; the rest is a signing error. */
const ERROR_KEYS: Partial<Record<SigningApiErrorKind, string>> = {
    [SigningApiErrorKind.FreshLogin]: "signing.serverHeld.freshLogin",
    [SigningApiErrorKind.Forbidden]: "signing.serverHeld.forbidden",
}

/** Translation keys of the refused checks this dialog explains. */
const REFUSAL_KEYS: Partial<Record<CertificateCheckId, string>> = {
    [CertificateCheckId.NotRevoked]: "signing.serverHeld.keyDisabled",
    [CertificateCheckId.Registered]: "signing.serverHeld.transmissionConfiguration",
    [CertificateCheckId.TrustedIssuer]: "signing.serverHeld.noTrustee",
}

/** Why the server refused the signature: the failed check's explanation, or the kind's. */
const errorKey = (failure: unknown, kind: SigningApiErrorKind): string =>
    (failure instanceof SigningApiError && kind === SigningApiErrorKind.Refused && failure.check
        ? REFUSAL_KEYS[failure.check]
        : undefined) ??
    ERROR_KEYS[kind] ??
    "signing.widget.signError"

export interface IServerHeldSigningDialogProps {
    data: ISigningPanelData
    api: ISigningApi
    /** The signature the member started before signing in again: it resumes at once. */
    resume?: IServerHeldSigningResume | null
    /** Where the signature waits during the sign-in; session storage by default. */
    storage?: ServerHeldSigningStorage
    onClose: () => void
    /** After the server accepted the signature. */
    onSigned?: (result: IApproveSigningRequestOutput) => void
    /** The request stopped waiting or changed while the dialog was open. */
    onRequestChanged?: () => void
}

/**
 * Signs a request with the signer's server-held key: the signer checks what
 * is signed (a document by its SHA-256, which they confirm they checked),
 * signs in again with their second factor, and the server signs. When the server
 * finds that sign-in too old, the signer signs in once more.
 */
export const ServerHeldSigningDialog: React.FC<IServerHeldSigningDialogProps> = ({
    data,
    api,
    resume,
    storage,
    onClose,
    onSigned,
    onRequestChanged,
}) => {
    const {t, i18n} = useTranslation()
    const {
        userId,
        hasFreshServerHeldSigningStepUp,
        spendServerHeldSigningStepUp,
        reauthForServerHeldSigning,
    } = useContext(AuthContext)
    const titleId = useId()
    const signedView = useSignedView(data)
    const format = useSigningFormat(data.time_zone)
    const [phase, setPhase] = useState(Phase.Review)
    const [error, setError] = useState<string | null>(null)
    const [closed, setClosed] = useState<IClosed | null>(null)
    const [signed, setSigned] = useState<{result: IApproveSigningRequestOutput; at: Date} | null>(
        null
    )
    const busy = useRef(false)
    const resumed = useRef(false)
    const {request} = data
    const withDocument = documentKindOf(request) !== DocumentKind.NoDocument
    const resumeAttempt =
        resume?.request_id === request.id && resume.payload_sha256 === request.payload_sha256
            ? resume.attempt
            : null
    // A signature resumed after the sign-in was confirmed before it.
    const [confirmed, setConfirmed] = useState(!withDocument || resumeAttempt !== null)

    const signIn = async (attempt: ServerHeldSigningAttempt) => {
        const target = storage ?? serverHeldSigningStorage()
        const saved = saveServerHeldSigningResume(
            target,
            {
                request_id: request.id,
                election_event_id: request.election_event_id,
                tenant_id: request.tenant_id,
                user_id: userId,
                payload_sha256: request.payload_sha256,
                attempt,
            },
            Date.now()
        )
        if (!saved) {
            setError("signing.serverHeld.signInError")
            setPhase(Phase.Review)
            return
        }
        setPhase(Phase.SigningIn)
        try {
            await reauthForServerHeldSigning(window.location.href)
        } catch {
            forgetServerHeldSigningResume(target)
            setError("signing.serverHeld.signInError")
            setPhase(Phase.Review)
        }
    }

    const sign = async (attempt: ServerHeldSigningAttempt) => {
        if (busy.current || closed || !api.approveServerHeld) return
        busy.current = true
        setError(null)
        setPhase(Phase.Signing)
        try {
            // Right before signing: still waiting, still the payload shown.
            const changed = closedOf(validatePanel(await api.getRequest(request.id)), data)
            if (changed) {
                setClosed(changed)
                setPhase(Phase.Review)
                onRequestChanged?.()
                return
            }
            if (!hasFreshServerHeldSigningStepUp()) {
                await signIn(attempt)
                return
            }
            spendServerHeldSigningStepUp()
            const result = await api.approveServerHeld(request.id)
            setSigned({result, at: new Date()})
            setPhase(Phase.Review)
            onSigned?.(result)
        } catch (failure) {
            const kind =
                failure instanceof SigningApiError ? failure.kind : SigningApiErrorKind.Other
            if (
                kind === SigningApiErrorKind.FreshLogin &&
                attempt === ServerHeldSigningAttempt.First
            ) {
                await signIn(ServerHeldSigningAttempt.Retry)
                return
            }
            // After a refused signature, the request may have moved on.
            const now =
                kind === SigningApiErrorKind.AlreadySigned
                    ? null
                    : await api
                          .getRequest(request.id)
                          .then(validatePanel)
                          .catch(() => null)
            const changed =
                kind === SigningApiErrorKind.AlreadySigned
                    ? {message: "signing.widget.alreadySigned"}
                    : now && closedOf(now, data)
            if (changed) {
                setClosed(changed)
                onRequestChanged?.()
            } else {
                setError(errorKey(failure, kind))
            }
            setPhase(Phase.Review)
        } finally {
            busy.current = false
        }
    }

    const signRef = useRef(sign)
    signRef.current = sign
    useEffect(() => {
        if (!resumeAttempt || resumed.current || !signedView.verified) return
        resumed.current = true
        signRef.current(resumeAttempt).catch(() => undefined)
    }, [resumeAttempt, signedView.verified])

    const working = phase !== Phase.Review
    const close = () => {
        if (!working) onClose()
    }
    const next =
        signed && signed.result.count < signed.result.required
            ? pendingSigners(data, userId).map(signerName)
            : []

    return (
        <Dialog open onClose={close} fullWidth maxWidth="sm" aria-labelledby={titleId}>
            <DialogTitle id={titleId} sx={{display: "flex", alignItems: "center", gap: 1}}>
                <DrawIcon aria-hidden />
                {t("signing.dialog.title", {object: actionObject(t, request.action)})}
            </DialogTitle>
            <DialogContent>
                {signed ? (
                    <Stack
                        role="status"
                        spacing={1.5}
                        sx={{alignItems: "center", textAlign: "center", py: 2}}
                    >
                        <CheckCircleIcon color="success" sx={{fontSize: 56}} aria-hidden />
                        <Typography variant="h5" component="p">
                            {t("signing.dialog.signed.title")}
                        </Typography>
                        <Typography>{requestTitle(t, data)}</Typography>
                        <Typography color="text.secondary">
                            {format.time(signed.at)}
                            {" · "}
                            {t("signing.serverHeld.signedWithKey")}
                        </Typography>
                        <Typography sx={{fontWeight: 700}}>
                            {signed.result.count >= signed.result.required
                                ? t("signing.dialog.signed.allIn", {total: signed.result.required})
                                : t("signing.dialog.signed.count", {
                                      n: signed.result.count,
                                      total: signed.result.required,
                                  })}
                        </Typography>
                        {next.length ? (
                            <Typography color="text.secondary">
                                {t("signing.dialog.signed.next", {
                                    names: formatList(next, i18n.language),
                                })}
                            </Typography>
                        ) : null}
                    </Stack>
                ) : (
                    <Stack spacing={2}>
                        <CheckStep
                            data={data}
                            api={api}
                            confirmed={confirmed}
                            onConfirm={setConfirmed}
                        />
                        <Alert severity="info">
                            {t(
                                withDocument
                                    ? "signing.serverHeld.noteDocument"
                                    : "signing.serverHeld.note"
                            )}
                        </Alert>
                        {closed ? (
                            <Alert severity="warning">
                                {t(closed.message, {
                                    reason: closed.reason ? t(closed.reason) : undefined,
                                })}
                            </Alert>
                        ) : error ? (
                            <Alert severity="error">{t(error)}</Alert>
                        ) : null}
                    </Stack>
                )}
            </DialogContent>
            <DialogActions sx={{px: 3, pb: 2}}>
                {signed ? (
                    <Button variant="contained" onClick={onClose}>
                        {t("signing.widget.done")}
                    </Button>
                ) : (
                    <>
                        <Button onClick={close} disabled={working}>
                            {t("signing.dialog.cancel")}
                        </Button>
                        <Button
                            variant="contained"
                            disabled={working || !signedView.verified || !!closed || !confirmed}
                            startIcon={
                                working ? (
                                    <CircularProgress size={16} color="inherit" aria-hidden />
                                ) : (
                                    <DrawIcon />
                                )
                            }
                            onClick={() => {
                                sign(ServerHeldSigningAttempt.First).catch(() => undefined)
                            }}
                        >
                            {phase === Phase.SigningIn
                                ? t("signing.serverHeld.signingIn")
                                : phase === Phase.Signing
                                  ? t("signing.widget.signing")
                                  : t("signing.dialog.sign")}
                        </Button>
                    </>
                )}
            </DialogActions>
        </Dialog>
    )
}
