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
    Chip,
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
import {VoteNotificationSection} from "./VoteNotifications/VoteNotificationSection"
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
    MIN_RETRY_WINDOW_SECS,
    settingsFromForm,
} from "./VoteNotifications/voteNotificationSettings"

const CERTIFICATE_ROWS = 3
const CERTIFICATE_MAX_ROWS = 12
const CODES_ROWS = 4
const DEFAULT_RETRY_WINDOW_SECS = 86400

type TextFormField = Exclude<
    keyof IVoteNotificationForm,
    "policy" | "keys" | "retriesNoUnauthorized"
>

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
            setSaveError(
                t(`integrationsScreen.voteNotifications.errors.${result.error}`, {
                    seconds: MIN_RETRY_WINDOW_SECS,
                })
            )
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

    const enabled = form.policy === ETenantVoteNotificationPolicy.ENABLED

    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 3, p: 2, maxWidth: 1200}}>
            <Divider />
            <Box>
                <Box sx={{display: "flex", alignItems: "center", gap: 1.5, flexWrap: "wrap"}}>
                    <Typography variant="h5" component="h2" sx={{m: 0}}>
                        {t("integrationsScreen.voteNotifications.title")}
                    </Typography>
                    <Chip
                        size="small"
                        color={enabled ? "success" : "default"}
                        variant={enabled ? "filled" : "outlined"}
                        label={t(
                            `integrationsScreen.voteNotifications.policy.options.${form.policy}`
                        )}
                    />
                </Box>
                <Typography variant="body2" color="text.secondary">
                    {t("integrationsScreen.voteNotifications.subtitle")}
                </Typography>
            </Box>
            {error ? (
                <Alert severity="error">
                    {t("integrationsScreen.voteNotifications.loadError", {error: error.message})}
                </Alert>
            ) : null}

            <VoteNotificationSection
                title={t("integrationsScreen.voteNotifications.policy.label")}
                description={t("integrationsScreen.voteNotifications.policy.helperText")}
            >
                <TextField
                    select
                    size="small"
                    label={t("integrationsScreen.voteNotifications.policy.label")}
                    disabled={saving}
                    value={form.policy}
                    onChange={(event) =>
                        setForm((current) => ({
                            ...current,
                            policy: event.target.value as ETenantVoteNotificationPolicy,
                        }))
                    }
                    sx={{maxWidth: 320}}
                >
                    {Object.values(ETenantVoteNotificationPolicy).map((policy) => (
                        <MenuItem key={policy} value={policy}>
                            {t(`integrationsScreen.voteNotifications.policy.options.${policy}`)}
                        </MenuItem>
                    ))}
                </TextField>
            </VoteNotificationSection>

            <VoteNotificationSection
                title={t("integrationsScreen.voteNotifications.receiver.title")}
            >
                <Box
                    sx={{
                        display: "grid",
                        gridTemplateColumns: {xs: "1fr", md: "1fr 1fr"},
                        columnGap: 2,
                        rowGap: 2,
                        alignItems: "start",
                    }}
                >
                    <TextField
                        label={t("integrationsScreen.voteNotifications.receiver.endpoint")}
                        helperText={t("integrationsScreen.voteNotifications.receiver.endpointHelp")}
                        value={form.endpoint}
                        onChange={setField("endpoint")}
                        disabled={saving}
                        type="url"
                        required
                        size="small"
                        sx={{gridColumn: "1 / -1"}}
                    />
                    <TextField
                        label={t("integrationsScreen.voteNotifications.receiver.issuer")}
                        helperText={t("integrationsScreen.voteNotifications.receiver.issuerHelp")}
                        value={form.issuer}
                        onChange={setField("issuer")}
                        disabled={saving}
                        required
                        size="small"
                    />
                    <TextField
                        label={t("integrationsScreen.voteNotifications.receiver.audience")}
                        helperText={t("integrationsScreen.voteNotifications.receiver.audienceHelp")}
                        value={form.audience}
                        onChange={setField("audience")}
                        disabled={saving}
                        required
                        size="small"
                    />
                    <TextField
                        label={t("integrationsScreen.voteNotifications.receiver.retryWindow")}
                        helperText={t(
                            "integrationsScreen.voteNotifications.receiver.retryWindowHelp",
                            {seconds: DEFAULT_RETRY_WINDOW_SECS}
                        )}
                        value={form.retryWindowSecs}
                        onChange={setField("retryWindowSecs")}
                        disabled={saving}
                        type="number"
                        placeholder={String(DEFAULT_RETRY_WINDOW_SECS)}
                        slotProps={{htmlInput: {min: MIN_RETRY_WINDOW_SECS, step: 1}}}
                        size="small"
                    />
                    <TextField
                        label={t("integrationsScreen.voteNotifications.receiver.retryableCodes")}
                        helperText={t(
                            `integrationsScreen.voteNotifications.receiver.${
                                form.retriesNoUnauthorized
                                    ? "retryableCodesNoneHelp"
                                    : "retryableCodesHelp"
                            }`
                        )}
                        value={form.retryableUnauthorizedCodes}
                        onChange={setField("retryableUnauthorizedCodes")}
                        disabled={saving}
                        multiline
                        maxRows={CODES_ROWS}
                        size="small"
                    />
                    <TextField
                        label={t(
                            "integrationsScreen.voteNotifications.receiver.trustedCertificates"
                        )}
                        helperText={t(
                            "integrationsScreen.voteNotifications.receiver.trustedCertificatesHelp"
                        )}
                        value={form.trustedCertificates}
                        onChange={setField("trustedCertificates")}
                        disabled={saving}
                        multiline
                        minRows={CERTIFICATE_ROWS}
                        maxRows={CERTIFICATE_MAX_ROWS}
                        size="small"
                        sx={{gridColumn: "1 / -1"}}
                        slotProps={{
                            htmlInput: {
                                spellCheck: false,
                                style: {fontFamily: "monospace", fontSize: "0.8rem"},
                            },
                        }}
                    />
                </Box>
            </VoteNotificationSection>

            <VoteNotificationSection
                title={t("integrationsScreen.voteNotifications.keys.title")}
                description={t("integrationsScreen.voteNotifications.keys.helperText")}
                action={
                    <Button
                        variant="outlined"
                        startIcon={<UploadFileIcon />}
                        onClick={() => setImportOpen(true)}
                        disabled={saving}
                    >
                        {t("integrationsScreen.voteNotifications.keys.importButton")}
                    </Button>
                }
            >
                <VoteNotificationKeysTable keys={form.keys} publicKeys={publicKeys} />
            </VoteNotificationSection>

            {saveError ? <Alert severity="error">{saveError}</Alert> : null}
            <Box sx={{display: "flex", justifyContent: "flex-end"}}>
                <Button
                    variant="contained"
                    startIcon={saving ? <CircularProgress size={16} /> : <SaveIcon />}
                    onClick={handleSave}
                    disabled={saving}
                >
                    {t("integrationsScreen.voteNotifications.save")}
                </Button>
            </Box>

            <VoteNotificationStatusPanel tenantId={tenantId} />

            <ImportVoteNotificationKeyDialog
                open={importOpen}
                onClose={() => setImportOpen(false)}
                onImported={handleImported}
            />
        </Box>
    )
}
