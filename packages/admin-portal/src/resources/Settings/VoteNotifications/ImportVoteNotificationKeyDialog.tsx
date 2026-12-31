// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useRef, useState} from "react"
import {useMutation} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {
    Alert,
    Box,
    Button,
    CircularProgress,
    Dialog,
    DialogActions,
    DialogContent,
    DialogTitle,
    MenuItem,
    TextField,
    Typography,
} from "@mui/material"
import UploadFileIcon from "@mui/icons-material/UploadFile"
import {IMPORT_VOTE_NOTIFICATION_KEY} from "@/queries/ImportVoteNotificationKey"
import {VOTE_NOTIFICATION_REQUEST_CONTEXT} from "./browserFiles"
import {
    EVoteNotificationKeyAlgorithm,
    IImportVoteNotificationKeyResult,
    IVoteNotificationPublicKey,
} from "./types"
import {isValidKid, localDateTimeToUtc, toLocalDateTimeInput} from "./voteNotificationSettings"

const KEY_GENERATION_COMMAND =
    "openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out key.pem"
const PEM_FILE_TYPES = ".pem,.key,.txt"
const PRIVATE_KEY_ROWS = 8

interface ImportVoteNotificationKeyDialogProps {
    open: boolean
    onClose: () => void
    onImported: (key: IVoteNotificationPublicKey) => void
}

export const ImportVoteNotificationKeyDialog: React.FC<ImportVoteNotificationKeyDialogProps> = ({
    open,
    onClose,
    onImported,
}) => {
    const {t} = useTranslation()
    const [kid, setKid] = useState("")
    const [alg, setAlg] = useState<EVoteNotificationKeyAlgorithm>(
        EVoteNotificationKeyAlgorithm.RS256
    )
    const [activeFrom, setActiveFrom] = useState(() => toLocalDateTimeInput(new Date()))
    const [privateKey, setPrivateKey] = useState("")
    const [error, setError] = useState<string | null>(null)
    /** The file being read. The contents of any other are ignored when they arrive. */
    const reading = useRef<File | null>(null)

    const [importKey, {loading}] = useMutation<IImportVoteNotificationKeyResult>(
        IMPORT_VOTE_NOTIFICATION_KEY,
        {context: VOTE_NOTIFICATION_REQUEST_CONTEXT}
    )

    const reset = () => {
        reading.current = null
        setKid("")
        setAlg(EVoteNotificationKeyAlgorithm.RS256)
        setActiveFrom(toLocalDateTimeInput(new Date()))
        setPrivateKey("")
        setError(null)
    }

    const handleClose = () => {
        if (loading) {
            return
        }
        reset()
        onClose()
    }

    const handleFile = async (event: React.ChangeEvent<HTMLInputElement>) => {
        const file = event.target.files?.[0]
        event.target.value = ""
        if (!file) {
            return
        }
        reading.current = file
        const contents = await file.text().catch(() => undefined)
        if (reading.current !== file) {
            return
        }
        if (contents === undefined) {
            setError(t("integrationsScreen.voteNotifications.importDialog.fileReadError"))
            return
        }
        setPrivateKey(contents)
        setError(null)
    }

    const handleImport = async () => {
        const trimmedKid = kid.trim()
        if (!isValidKid(trimmedKid)) {
            setError(t("integrationsScreen.voteNotifications.importDialog.invalidKid"))
            return
        }
        const activeFromUtc = localDateTimeToUtc(activeFrom)
        if (!activeFromUtc) {
            setError(t("integrationsScreen.voteNotifications.importDialog.invalidActiveFrom"))
            return
        }
        if (privateKey.trim() === "") {
            setError(t("integrationsScreen.voteNotifications.importDialog.missingPrivateKey"))
            return
        }

        setError(null)
        try {
            const {data} = await importKey({
                variables: {kid: trimmedKid, alg, activeFrom: activeFromUtc, privateKey},
            })
            const imported = data?.import_vote_notification_key
            if (!imported) {
                setError(
                    t("integrationsScreen.voteNotifications.importDialog.error", {
                        error: t("integrationsScreen.voteNotifications.noAnswer"),
                    })
                )
                return
            }
            reset()
            onImported(imported)
        } catch (importError) {
            setError(
                t("integrationsScreen.voteNotifications.importDialog.error", {
                    error: importError instanceof Error ? importError.message : String(importError),
                })
            )
        } finally {
            setPrivateKey("")
        }
    }

    return (
        <Dialog open={open} onClose={handleClose} fullWidth maxWidth="md">
            <DialogTitle>
                {t("integrationsScreen.voteNotifications.importDialog.title")}
            </DialogTitle>
            <DialogContent>
                <Box sx={{display: "flex", flexDirection: "column", gap: 2, pt: 1}}>
                    <Typography variant="body2">
                        {t("integrationsScreen.voteNotifications.importDialog.generateHelp")}
                    </Typography>
                    <Box
                        component="pre"
                        sx={{
                            m: 0,
                            p: 1,
                            bgcolor: "grey.100",
                            borderRadius: 1,
                            fontFamily: "monospace",
                            fontSize: "0.8rem",
                            overflowX: "auto",
                        }}
                    >
                        {KEY_GENERATION_COMMAND}
                    </Box>
                    <Alert severity="warning">
                        {t("integrationsScreen.voteNotifications.importDialog.secretNotice")}
                    </Alert>
                    <TextField
                        label={t("integrationsScreen.voteNotifications.keys.kid")}
                        helperText={t("integrationsScreen.voteNotifications.importDialog.kidHelp")}
                        value={kid}
                        onChange={(event) => setKid(event.target.value)}
                        required
                    />
                    <TextField
                        select
                        label={t("integrationsScreen.voteNotifications.keys.alg")}
                        value={alg}
                        onChange={(event) =>
                            setAlg(event.target.value as EVoteNotificationKeyAlgorithm)
                        }
                        required
                    >
                        {Object.values(EVoteNotificationKeyAlgorithm).map((value) => (
                            <MenuItem key={value} value={value}>
                                {value}
                            </MenuItem>
                        ))}
                    </TextField>
                    <TextField
                        type="datetime-local"
                        label={t("integrationsScreen.voteNotifications.keys.activeFrom")}
                        helperText={t(
                            "integrationsScreen.voteNotifications.importDialog.activeFromHelp"
                        )}
                        value={activeFrom}
                        onChange={(event) => setActiveFrom(event.target.value)}
                        slotProps={{inputLabel: {shrink: true}}}
                        required
                    />
                    <TextField
                        label={t("integrationsScreen.voteNotifications.importDialog.privateKey")}
                        value={privateKey}
                        onChange={(event) => setPrivateKey(event.target.value)}
                        multiline
                        minRows={PRIVATE_KEY_ROWS}
                        maxRows={PRIVATE_KEY_ROWS}
                        autoComplete="off"
                        slotProps={{
                            htmlInput: {
                                spellCheck: false,
                                style: {fontFamily: "monospace", fontSize: "0.8rem"},
                            },
                        }}
                        required
                    />
                    <Box>
                        <Button component="label" startIcon={<UploadFileIcon />}>
                            {t("integrationsScreen.voteNotifications.importDialog.chooseFile")}
                            <input
                                type="file"
                                hidden
                                accept={PEM_FILE_TYPES}
                                onChange={handleFile}
                            />
                        </Button>
                    </Box>
                    {error ? <Alert severity="error">{error}</Alert> : null}
                </Box>
            </DialogContent>
            <DialogActions>
                <Button onClick={handleClose} disabled={loading}>
                    {t("common.label.cancel")}
                </Button>
                <Button variant="contained" onClick={handleImport} disabled={loading}>
                    {loading ? (
                        <CircularProgress size={20} />
                    ) : (
                        t("integrationsScreen.voteNotifications.importDialog.submit")
                    )}
                </Button>
            </DialogActions>
        </Dialog>
    )
}
