// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {forwardRef, useEffect, useImperativeHandle, useState} from "react"
import {useMutation, useQuery} from "@apollo/client"
import {
    Accordion,
    AccordionDetails,
    AccordionSummary,
    Checkbox,
    FormControlLabel,
    Grid,
    TextField,
    Typography,
} from "@mui/material"
import ExpandMoreIcon from "@mui/icons-material/ExpandMore"
import {useNotify} from "react-admin"
import {useTranslation} from "react-i18next"
import {ElectionHeaderStyles} from "@/components/styles/ElectionHeaderStyles"
import {
    EVoterviewTransportPolicy,
    GET_VOTERVIEW_CONNECTION,
    GetVoterviewConnectionQuery,
    UPDATE_VOTERVIEW_CONNECTION,
    UpdateVoterviewConnectionMutation,
} from "@/queries/VoterviewConnection"
import {IPermissions} from "@/types/keycloak"
import {validateVoterviewConnection, VoterviewConnectionForm} from "./voterviewConnectionValidation"

const EMPTY_CONNECTION: VoterviewConnectionForm = {
    url: "",
    usr: "",
    psw: "",
    transport_policy: EVoterviewTransportPolicy.HTTPS_ONLY,
}

export interface VoterviewConnectionAccordionHandle {
    save: () => Promise<boolean>
}

interface VoterviewConnectionAccordionProps {
    electionEventId?: string
    canEdit: boolean
    expanded: boolean
    onChange: () => void
    onDirty: () => void
}

/**
 * The VoterView connection of a Datafix election event. The stored password is
 * never shown, and saving any change needs it again: the address can't be
 * changed on its own.
 */
export const VoterviewConnectionAccordion = forwardRef<
    VoterviewConnectionAccordionHandle,
    VoterviewConnectionAccordionProps
>(({electionEventId, canEdit, expanded, onChange, onDirty}, ref) => {
    const {t, i18n} = useTranslation()
    const notify = useNotify()
    const [connection, setConnection] = useState<VoterviewConnectionForm>(EMPTY_CONNECTION)
    const [dirty, setDirty] = useState(false)

    const {
        data,
        loading,
        error: queryError,
        refetch,
    } = useQuery<GetVoterviewConnectionQuery>(GET_VOTERVIEW_CONNECTION, {
        variables: {
            election_event_id: electionEventId,
        },
        skip: !electionEventId,
        fetchPolicy: "network-only",
        context: {
            headers: {
                "x-hasura-role": IPermissions.ELECTION_EVENT_READ,
            },
        },
    })
    const [updateConnection] = useMutation<UpdateVoterviewConnectionMutation>(
        UPDATE_VOTERVIEW_CONNECTION,
        {
            context: {
                headers: {
                    "x-hasura-role": IPermissions.ELECTION_EVENT_WRITE,
                },
            },
        }
    )

    const stored = data?.get_voterview_connection

    useEffect(() => {
        if (stored && !dirty) {
            setConnection({
                url: stored.url ?? "",
                usr: stored.usr ?? "",
                psw: "",
                transport_policy: stored.transport_policy ?? EVoterviewTransportPolicy.HTTPS_ONLY,
            })
        }
    }, [stored, dirty])

    const setValue = (change: Partial<VoterviewConnectionForm>) => {
        setConnection((current) => ({...current, ...change}))
        setDirty(true)
        onDirty()
    }

    useImperativeHandle(ref, () => ({
        save: async () => {
            if (!dirty) {
                return true
            }
            if (!electionEventId || !stored) {
                notify(t("electionEventScreen.field.voterviewConnection.errors.notLoaded"), {
                    type: "error",
                })
                return false
            }
            const validationError = validateVoterviewConnection(connection)
            if (validationError) {
                notify(
                    t(`electionEventScreen.field.voterviewConnection.errors.${validationError}`),
                    {type: "error"}
                )
                return false
            }

            try {
                const response = await updateConnection({
                    variables: {
                        election_event_id: electionEventId,
                        ...connection,
                        url: connection.url.trim(),
                    },
                })
                if (!response.data?.update_voterview_connection.updated) {
                    throw new Error("VoterView connection was not updated")
                }
                setDirty(false)
                await refetch()
                return true
            } catch (error) {
                console.error("Error updating the VoterView connection", error)
                notify(t("electionEventScreen.field.voterviewConnection.errors.notSaved"), {
                    type: "error",
                })
                return false
            }
        },
    }))

    const inputsDisabled = !canEdit || loading || Boolean(queryError) || !data

    return (
        <Accordion
            className="election-event-voterview-connection-accordion"
            sx={{width: "100%"}}
            expanded={expanded}
            onChange={onChange}
        >
            <AccordionSummary
                expandIcon={<ExpandMoreIcon id="election-event-data-voterview-connection" />}
            >
                <ElectionHeaderStyles.Wrapper>
                    <ElectionHeaderStyles.Title>
                        {t("electionEventScreen.edit.voterview_connection")}
                    </ElectionHeaderStyles.Title>
                </ElectionHeaderStyles.Wrapper>
            </AccordionSummary>
            <AccordionDetails>
                {queryError ? (
                    <Typography color="error">
                        {t("electionEventScreen.field.voterviewConnection.errors.notLoaded")}
                    </Typography>
                ) : loading ? (
                    <Typography>{t("loading")}</Typography>
                ) : (
                    <>
                        {stored?.configured ? (
                            <Typography
                                className="election-event-voterview-connection-saved-at"
                                sx={{marginBottom: 2}}
                            >
                                {t("electionEventScreen.field.voterviewConnection.savedAt", {
                                    date: stored.saved_at
                                        ? new Date(stored.saved_at).toLocaleString(i18n.language)
                                        : "-",
                                })}
                            </Typography>
                        ) : (
                            <Typography
                                className="election-event-voterview-connection-not-configured"
                                color="warning.main"
                                sx={{marginBottom: 2}}
                            >
                                {t("electionEventScreen.field.voterviewConnection.notConfigured")}
                            </Typography>
                        )}
                        <Grid container spacing={2}>
                            <Grid size={12}>
                                <TextField
                                    className="election-event-voterview-connection-url"
                                    fullWidth
                                    type="url"
                                    label={t("electionEventScreen.field.voterviewConnection.url")}
                                    disabled={inputsDisabled}
                                    value={connection.url}
                                    onChange={(event) => setValue({url: event.target.value})}
                                />
                            </Grid>
                            <Grid size={{xs: 12, sm: 6}}>
                                <TextField
                                    className="election-event-voterview-connection-usr"
                                    fullWidth
                                    label={t("electionEventScreen.field.voterviewConnection.usr")}
                                    disabled={inputsDisabled}
                                    value={connection.usr}
                                    onChange={(event) => setValue({usr: event.target.value})}
                                    slotProps={{htmlInput: {autoComplete: "off"}}}
                                />
                            </Grid>
                            <Grid size={{xs: 12, sm: 6}}>
                                <TextField
                                    className="election-event-voterview-connection-psw"
                                    fullWidth
                                    type="password"
                                    label={t("electionEventScreen.field.voterviewConnection.psw")}
                                    helperText={t(
                                        "electionEventScreen.field.voterviewConnection.pswHelp"
                                    )}
                                    disabled={inputsDisabled}
                                    value={connection.psw}
                                    onChange={(event) => setValue({psw: event.target.value})}
                                    slotProps={{htmlInput: {autoComplete: "new-password"}}}
                                />
                            </Grid>
                        </Grid>
                        <FormControlLabel
                            className="election-event-voterview-connection-allow-plaintext"
                            control={
                                <Checkbox
                                    disabled={inputsDisabled}
                                    checked={
                                        connection.transport_policy ===
                                        EVoterviewTransportPolicy.ALLOW_PLAINTEXT
                                    }
                                    onChange={(event) =>
                                        setValue({
                                            transport_policy: event.target.checked
                                                ? EVoterviewTransportPolicy.ALLOW_PLAINTEXT
                                                : EVoterviewTransportPolicy.HTTPS_ONLY,
                                        })
                                    }
                                />
                            }
                            label={t(
                                "electionEventScreen.field.voterviewConnection.allowPlaintext"
                            )}
                        />
                    </>
                )}
            </AccordionDetails>
        </Accordion>
    )
})

VoterviewConnectionAccordion.displayName = "VoterviewConnectionAccordion"
