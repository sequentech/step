// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useEffect, useState} from "react"
import {useMutation, useQuery} from "@apollo/client"
import {useNotify, useRefresh} from "react-admin"
import {useTranslation} from "react-i18next"
import {
    Alert,
    Box,
    Button,
    CircularProgress,
    Divider,
    MenuItem,
    TextField,
    Typography,
} from "@mui/material"
import SaveIcon from "@mui/icons-material/Save"
import UploadFileIcon from "@mui/icons-material/UploadFile"
import {ETenantVoteNotificationPolicy} from "@sequentech/ui-core"
import {GET_VOTE_NOTIFICATION_SETTINGS} from "@/queries/GetVoteNotificationSettings"
import {SAVE_VOTE_NOTIFICATION_SETTINGS} from "@/queries/SaveVoteNotificationSettings"
import {VOTE_NOTIFICATION_REQUEST_CONTEXT} from "./VoteNotifications/browserFiles"
import {ImportVoteNotificationKeyDialog} from "./VoteNotifications/ImportVoteNotificationKeyDialog"
import {VoteNotificationKeysTable} from "./VoteNotifications/VoteNotificationKeysTable"
import {VoteNotificationStatusPanel} from "./VoteNotifications/VoteNotificationStatusPanel"
import {
    IGetVoteNotificationSettingsResult,
    ISaveVoteNotificationSettingsResult,
    IVoteNotificationForm,
    IVoteNotificationPublicKey,
    IVoteNotificationSettingsOutput,
} from "./VoteNotifications/types"
import {
    addKey,
    EMPTY_VOTE_NOTIFICATION_FORM,
    formFromSettings,
    mergePublicKeys,
    settingsFromForm,
} from "./VoteNotifications/voteNotificationSettings"

const CERTIFICATE_ROWS = 6
const CODES_ROWS = 3
const DEFAULT_RETRY_WINDOW_SECS = 86400

type TextFormField = Exclude<keyof IVoteNotificationForm, "policy" | "keys">

const errorMessage = (error: unknown): string =>
    error instanceof Error ? error.message : String(error)

interface SettingsVoteNotificationsProps {
    tenantId: string
}

export const SettingsVoteNotifications: React.FC<SettingsVoteNotificationsProps> = ({tenantId}) => {
    const {t} = useTranslation()
    const notify = useNotify()
    const refreshTenant = useRefresh()
    const [form, setForm] = useState<IVoteNotificationForm>(EMPTY_VOTE_NOTIFICATION_FORM)
    const [publicKeys, setPublicKeys] = useState<IVoteNotificationPublicKey[]>([])
    const [importOpen, setImportOpen] = useState(false)
    const [saveError, setSaveError] = useState<string | null>(null)

    const {data, loading, error} = useQuery<IGetVoteNotificationSettingsResult>(
        GET_VOTE_NOTIFICATION_SETTINGS,
        {fetchPolicy: "network-only", context: VOTE_NOTIFICATION_REQUEST_CONTEXT}
    )
    const [saveSettings, {loading: saving}] = useMutation<ISaveVoteNotificationSettingsResult>(
        SAVE_VOTE_NOTIFICATION_SETTINGS,
        {context: VOTE_NOTIFICATION_REQUEST_CONTEXT}
    )

    const load = (output?: IVoteNotificationSettingsOutput | null) => {
        setForm(formFromSettings(output?.settings))
        setPublicKeys(output?.keys ?? [])
    }

    useEffect(() => {
        if (data) {
            load(data.vote_notification_settings)
        }
    }, [data])

    const setField = (field: TextFormField) => (event: React.ChangeEvent<HTMLInputElement>) => {
        const value = event.target.value
        setForm((current) => ({...current, [field]: value}))
    }

    const handleImported = (key: IVoteNotificationPublicKey) => {
        setForm((current) => ({...current, keys: addKey(current.keys, key)}))
        setPublicKeys((current) => mergePublicKeys(current, [key]))
        setImportOpen(false)
        notify(t("integrationsScreen.voteNotifications.importDialog.success", {kid: key.kid}), {
            type: "info",
        })
    }

    const handleSave = async () => {
        const result = settingsFromForm(form)
        if (result.error) {
            setSaveError(t(`integrationsScreen.voteNotifications.errors.${result.error}`))
            return
        }
        setSaveError(null)
        try {
            const {data: saved} = await saveSettings({variables: {settings: result.settings}})
            if (!saved?.save_vote_notification_settings) {
                throw new Error(t("integrationsScreen.voteNotifications.noAnswer"))
            }
            load(saved.save_vote_notification_settings)
            refreshTenant()
            notify(t("integrationsScreen.voteNotifications.saved"), {type: "success"})
        } catch (saveFailure) {
            setSaveError(
                t("integrationsScreen.voteNotifications.saveError", {
                    error: errorMessage(saveFailure),
                })
            )
        }
    }

    if (loading) {
        return (
            <Box sx={{display: "flex", justifyContent: "center", p: 4}}>
                <CircularProgress />
            </Box>
        )
    }

    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 3, p: 2}}>
            <Divider />
            <Box>
                <Typography variant="h5">
                    {t("integrationsScreen.voteNotifications.title")}
                </Typography>
                <Typography variant="body2" color="text.secondary">
                    {t("integrationsScreen.voteNotifications.subtitle")}
                </Typography>
            </Box>
            {error ? (
                <Alert severity="error">
                    {t("integrationsScreen.voteNotifications.loadError", {error: error.message})}
                </Alert>
            ) : null}

            <TextField
                select
                label={t("integrationsScreen.voteNotifications.policy.label")}
                helperText={t("integrationsScreen.voteNotifications.policy.helperText")}
                value={form.policy}
                onChange={(event) =>
                    setForm((current) => ({
                        ...current,
                        policy: event.target.value as ETenantVoteNotificationPolicy,
                    }))
                }
                sx={{maxWidth: 480}}
            >
                {Object.values(ETenantVoteNotificationPolicy).map((policy) => (
                    <MenuItem key={policy} value={policy}>
                        {t(`integrationsScreen.voteNotifications.policy.options.${policy}`)}
                    </MenuItem>
                ))}
            </TextField>

            <Box sx={{display: "flex", flexDirection: "column", gap: 2}}>
                <Typography variant="h6">
                    {t("integrationsScreen.voteNotifications.receiver.title")}
                </Typography>
                <TextField
                    label={t("integrationsScreen.voteNotifications.receiver.endpoint")}
                    helperText={t("integrationsScreen.voteNotifications.receiver.endpointHelp")}
                    value={form.endpoint}
                    onChange={setField("endpoint")}
                    type="url"
                    required
                />
                <TextField
                    label={t("integrationsScreen.voteNotifications.receiver.issuer")}
                    helperText={t("integrationsScreen.voteNotifications.receiver.issuerHelp")}
                    value={form.issuer}
                    onChange={setField("issuer")}
                    required
                />
                <TextField
                    label={t("integrationsScreen.voteNotifications.receiver.audience")}
                    helperText={t("integrationsScreen.voteNotifications.receiver.audienceHelp")}
                    value={form.audience}
                    onChange={setField("audience")}
                    required
                />
                <TextField
                    label={t("integrationsScreen.voteNotifications.receiver.retryWindow")}
                    helperText={t("integrationsScreen.voteNotifications.receiver.retryWindowHelp", {
                        seconds: DEFAULT_RETRY_WINDOW_SECS,
                    })}
                    value={form.retryWindowSecs}
                    onChange={setField("retryWindowSecs")}
                    type="number"
                    placeholder={String(DEFAULT_RETRY_WINDOW_SECS)}
                    slotProps={{htmlInput: {min: 0, step: 1}}}
                    sx={{maxWidth: 480}}
                />
                <TextField
                    label={t("integrationsScreen.voteNotifications.receiver.retryableCodes")}
                    helperText={t(
                        "integrationsScreen.voteNotifications.receiver.retryableCodesHelp"
                    )}
                    value={form.retryableUnauthorizedCodes}
                    onChange={setField("retryableUnauthorizedCodes")}
                    multiline
                    minRows={CODES_ROWS}
                />
                <TextField
                    label={t("integrationsScreen.voteNotifications.receiver.trustedCertificates")}
                    helperText={t(
                        "integrationsScreen.voteNotifications.receiver.trustedCertificatesHelp"
                    )}
                    value={form.trustedCertificates}
                    onChange={setField("trustedCertificates")}
                    multiline
                    minRows={CERTIFICATE_ROWS}
                    slotProps={{
                        htmlInput: {
                            spellCheck: false,
                            style: {fontFamily: "monospace", fontSize: "0.8rem"},
                        },
                    }}
                />
            </Box>

            <Box sx={{display: "flex", flexDirection: "column", gap: 2}}>
                <Typography variant="h6">
                    {t("integrationsScreen.voteNotifications.keys.title")}
                </Typography>
                <Typography variant="body2" color="text.secondary">
                    {t("integrationsScreen.voteNotifications.keys.helperText")}
                </Typography>
                <VoteNotificationKeysTable keys={form.keys} publicKeys={publicKeys} />
                <Box>
                    <Button startIcon={<UploadFileIcon />} onClick={() => setImportOpen(true)}>
                        {t("integrationsScreen.voteNotifications.keys.importButton")}
                    </Button>
                </Box>
            </Box>

            {saveError ? <Alert severity="error">{saveError}</Alert> : null}
            <Box>
                <Button
                    variant="contained"
                    startIcon={saving ? <CircularProgress size={16} /> : <SaveIcon />}
                    onClick={handleSave}
                    disabled={saving}
                >
                    {t("integrationsScreen.voteNotifications.save")}
                </Button>
            </Box>

            <Divider />
            <VoteNotificationStatusPanel tenantId={tenantId} />

            <ImportVoteNotificationKeyDialog
                open={importOpen}
                onClose={() => setImportOpen(false)}
                onImported={handleImported}
            />
        </Box>
    )
}
