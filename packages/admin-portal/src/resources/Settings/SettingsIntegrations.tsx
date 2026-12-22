// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useEffect, useRef, useState} from "react"

import {useTranslation} from "react-i18next"
import {useMutation} from "@apollo/client"
import {useFormContext} from "react-hook-form"
import {SimpleForm, useEditController, Toolbar, SaveButton, useNotify, TextInput} from "react-admin"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {AuthContext} from "@/providers/AuthContextProvider"
import {IPermissions} from "@/types/keycloak"
import {SetGoogleServiceAccountKeyMutation} from "@/gql/graphql"
import {SET_GOOGLE_SERVICE_ACCOUNT_KEY} from "@/queries/SetGoogleServiceAccountKey"

export const SettingsIntegrations = (): React.JSX.Element | null => {
    const [tenantId] = useTenantStore()
    const {t, i18n} = useTranslation()
    const notify = useNotify()
    const authContext = useContext(AuthContext)

    const {record, save, isLoading, refetch} = useEditController({
        resource: "sequent_backend_tenant",
        id: tenantId,
        redirect: false,
        // Pessimistic, so a save only counts once the server confirms it.
        mutationMode: "pessimistic",
    })

    const canEdit = authContext.isAuthorized(true, authContext.tenantId, [
        IPermissions.TENANT_WRITE,
    ])
    const [gapiKey, setGapiKey] = useState<object | null>(null)
    const [gapiEmail, setGapiEmail] = useState<string>("")
    const [gapiKeyChanged, setGapiKeyChanged] = useState<boolean>(false)
    const [gapiEmailChanged, setGapiEmailChanged] = useState<boolean>(false)
    const [saveDisabled, setSaveDisabled] = useState<boolean>(true)
    const [isSaving, setIsSaving] = useState<boolean>(false)
    // Storing a key removes the legacy copy from the tenant settings, but the
    // cached record keeps it until a refetch: later saves must not write it back.
    const serviceAccountKeyStored = useRef<boolean>(false)
    const [setGoogleServiceAccountKey] = useMutation<SetGoogleServiceAccountKeyMutation>(
        SET_GOOGLE_SERVICE_ACCOUNT_KEY
    )

    useEffect(() => {
        if (gapiKeyChanged || gapiEmailChanged) {
            setSaveDisabled(false)
        } else {
            setSaveDisabled(true)
        }
    }, [gapiKeyChanged, gapiEmailChanged])

    const handleGapiKeyChange = (
        event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>
    ) => {
        const inputValue = event.target.value
        try {
            const parsedGapiKey =
                !inputValue || inputValue.trim().length === 0 ? null : JSON.parse(inputValue)

            if (typeof parsedGapiKey === "object" && parsedGapiKey !== null) {
                setGapiKey(parsedGapiKey)
                setGapiKeyChanged(true)
            } else if (parsedGapiKey === null) {
                setGapiKey(null)
                setGapiKeyChanged(true)
            } else {
                notify(t("integrationsScreen.errors.invalidGapiKey"), {type: "error"})
            }
        } catch (error) {
            notify(t("integrationsScreen.errors.invalidGapiKey"), {type: "error"})
        }
    }

    const handleGapiEmailChange = (
        event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>
    ) => {
        const inputValue = event.target.value
        setGapiEmail(inputValue)
        setGapiEmailChanged(true)
    }

    // save() swallows errors, so its callbacks say whether the settings were stored.
    const saveSettings = async (settings: Record<string, unknown>): Promise<boolean> => {
        let saved = false
        await save!(
            {settings},
            {
                onSuccess: () => {
                    saved = true
                },
                onError: () => {
                    saved = false
                },
            }
        )
        return saved
    }

    // The inputs and Save stay disabled while this runs, so it saves exactly
    // what was submitted. A failed step keeps its draft for a retry.
    const onSave = async (clearKeyInput: () => void) => {
        setIsSaving(true)
        try {
            const storeGapiKey = gapiKeyChanged && gapiKey !== null
            if (storeGapiKey) {
                try {
                    await setGoogleServiceAccountKey({variables: {serviceAccountKey: gapiKey}})
                    serviceAccountKeyStored.current = true
                } catch (error) {
                    notify(t("integrationsScreen.errors.saveGapiKey"), {type: "error"})
                    return
                }
                notify(t("integrationsScreen.common.gapiKeySaved"), {type: "success"})
            }
            if (gapiKeyChanged) {
                // Only the key input is cleared: the stored key is never shown.
                clearKeyInput()
                setGapiKey(null)
                setGapiKeyChanged(false)
            }

            if (gapiEmailChanged) {
                const updatedSettings = {...(record?.settings ?? {})}
                if (serviceAccountKeyStored.current) {
                    delete updatedSettings.gapi_key
                }
                updatedSettings.gapi_email = gapiEmail.trim() !== "" ? gapiEmail : undefined
                if (!(await saveSettings(updatedSettings))) {
                    notify(t("integrationsScreen.errors.saveGapiEmail"), {type: "error"})
                    return
                }
                notify(t("integrationsScreen.common.gapiEmailSaved"), {type: "success"})
                setGapiEmail("")
                setGapiEmailChanged(false)
            } else if (storeGapiKey) {
                await refetch()
            }
        } finally {
            setIsSaving(false)
        }
    }

    if (isLoading) return null
    return (
        <SimpleForm
            toolbar={
                canEdit ? (
                    <SaveToolbar disabled={saveDisabled || isSaving} onSave={onSave} />
                ) : (
                    <Toolbar />
                )
            }
        >
            <TextInput
                multiline={true}
                maxRows={6}
                source={"gapi_key_input"}
                label={String(t("integrationsScreen.common.gapiKey"))}
                helperText={String(t("integrationsScreen.common.gapiKeyHelper"))}
                onChange={handleGapiKeyChange}
                readOnly={isSaving}
            />
            <TextInput
                source={"settings.gapi_email"}
                label={String(t("integrationsScreen.common.gapiEmail"))}
                onChange={handleGapiEmailChange}
                readOnly={isSaving}
            />
        </SimpleForm>
    )
}

type SaveToolbarProps = {
    disabled: boolean
    onSave: (clearKeyInput: () => void) => Promise<void>
}

// Rendered inside the form, so it can clear the key input without
// remounting the form and losing an unsaved email edit.
const SaveToolbar: React.FC<SaveToolbarProps> = ({disabled, onSave}) => {
    const {setValue} = useFormContext()

    return (
        <Toolbar>
            <SaveButton
                onClick={async () => {
                    await onSave(() => setValue("gapi_key_input", ""))
                }}
                type="button"
                disabled={disabled}
            />
        </Toolbar>
    )
}
