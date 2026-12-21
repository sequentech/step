// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useMemo, useState} from "react"
import {
    Alert,
    Box,
    Button,
    Chip,
    IconButton,
    MenuItem,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableRow,
    TextField,
    Typography,
} from "@mui/material"
import AddIcon from "@mui/icons-material/Add"
import DeleteOutlineIcon from "@mui/icons-material/DeleteOutline"
import {useGetOne} from "react-admin"
import {useFormContext, useWatch} from "react-hook-form"
import {useTranslation} from "react-i18next"
import {ITenantSettings} from "@sequentech/ui-core"
import {FormStyles} from "@/components/styles/FormStyles"
import {useMessagingAccounts} from "@/hooks/useMessagingAccounts"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {
    ITemplateApprovalRow,
    templateApprovalRows,
    templatePurpose,
} from "@/services/templateApproval"
import {LocalProviderBadge} from "@/components/LocalProviderBadge"
import {
    accountCapabilities,
    defaultTemplateButtons,
    localProviderReason,
} from "@/services/messaging"
import {
    EMessageChannel,
    EMessagePurpose,
    EMessagingProvider,
    ITemplateButton,
} from "@/types/messaging"
import {TemplateButtonsInput} from "@/components/TemplateButtonsInput"

export type InstantMessageChannel =
    | EMessageChannel.WHATSAPP
    | EMessageChannel.VIBER
    | EMessageChannel.MESSENGER

interface InstantMessageTemplateSectionProps {
    channel: InstantMessageChannel
}

const contentKey = (channel: InstantMessageChannel) => channel.toLowerCase()

const ParametersInput: React.FC<{source: string}> = ({source}) => {
    const {t} = useTranslation()
    const {setValue} = useFormContext()
    const watched = useWatch({name: source}) as string[] | undefined
    const parameters = Array.isArray(watched) ? watched : []
    const update = (next: string[]) => setValue(source, next, {shouldDirty: true})

    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 1}}>
            <Typography variant="body2" sx={{fontWeight: 500}}>
                {t("messaging.templates.parameters")}
            </Typography>
            <Typography variant="caption" color="text.secondary">
                {t("messaging.templates.parametersHelp")}
            </Typography>
            {parameters.map((parameter, index) => (
                <Box key={index} sx={{display: "flex", gap: 1, alignItems: "center"}}>
                    <TextField
                        size="small"
                        fullWidth
                        label={t("messaging.templates.parameter", {position: index + 1})}
                        value={parameter}
                        onChange={(event) =>
                            update(
                                parameters.map((value, position) =>
                                    position === index ? event.target.value : value
                                )
                            )
                        }
                    />
                    <IconButton
                        aria-label={String(
                            t("messaging.templates.removeParameter", {position: index + 1})
                        )}
                        onClick={() =>
                            update(parameters.filter((_value, position) => position !== index))
                        }
                    >
                        <DeleteOutlineIcon />
                    </IconButton>
                </Box>
            ))}
            <Box>
                <Button startIcon={<AddIcon />} onClick={() => update([...parameters, ""])}>
                    {t("messaging.templates.addParameter")}
                </Button>
            </Box>
        </Box>
    )
}

const ApprovalStatus: React.FC<{channel: InstantMessageChannel}> = ({channel}) => {
    const {t} = useTranslation()
    const [tenantId] = useTenantStore()
    const type = useWatch({name: "type"}) as string | undefined
    const purpose = templatePurpose(type)
    const {accounts, loading, canRead} = useMessagingAccounts({callbackStatus: true})
    const {data: tenant} = useGetOne("sequent_backend_tenant", {id: tenantId ?? ""})
    const channelAccounts = useMemo(
        () => accounts.filter((account) => account.channel === channel),
        [accounts, channel]
    )
    const [selectedId, setSelectedId] = useState<string>()
    const account =
        channelAccounts.find((candidate) => candidate.id === selectedId) ??
        channelAccounts.find((candidate) => candidate.is_default) ??
        channelAccounts[0]
    const languages = (tenant?.settings as ITenantSettings | undefined)?.language_conf
        ?.enabled_language_codes ?? ["en"]

    if (loading) {
        return null
    }
    if (!canRead) {
        return <Alert severity="info">{t("messaging.templates.noReadPermission")}</Alert>
    }
    if (!account) {
        return (
            <Alert severity="info">
                {t("messaging.templates.noAccount", {
                    channel: t(`messaging.channel.${channel}`),
                })}
            </Alert>
        )
    }
    const rows = templateApprovalRows(account.status, purpose, languages)
    const sendsText = !accountCapabilities(account)?.template_required_for.includes(purpose)
    const localReason = localProviderReason(account.sender, account.provider_deployment)
    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 1}}>
            <TextField
                select
                size="small"
                label={t("messaging.templates.account")}
                value={account.id}
                onChange={(event) => setSelectedId(event.target.value)}
                sx={{maxWidth: 400}}
            >
                {channelAccounts.map((candidate) => (
                    <MenuItem key={candidate.id} value={candidate.id}>
                        {candidate.name}
                    </MenuItem>
                ))}
            </TextField>
            {localReason && (
                <Box>
                    <LocalProviderBadge reason={localReason} />
                </Box>
            )}
            {sendsText ? (
                <Alert severity="info">{t("messaging.templates.sendsWrittenText")}</Alert>
            ) : (
                <ApprovalTable rows={rows} purpose={purpose} />
            )}
        </Box>
    )
}

const ApprovalTable: React.FC<{rows: ITemplateApprovalRow[]; purpose: EMessagePurpose}> = ({
    rows,
    purpose,
}) => {
    const {t} = useTranslation()
    return (
        <>
            <Table size="small" aria-label={String(t("messaging.templates.approvalTitle"))}>
                <TableHead>
                    <TableRow>
                        <TableCell>{t("messaging.templates.language")}</TableCell>
                        <TableCell>
                            {t("messaging.templates.approvalFor", {
                                purpose: t(`messaging.purpose.${purpose}`),
                            })}
                        </TableCell>
                    </TableRow>
                </TableHead>
                <TableBody>
                    {rows.map((row) => (
                        <TableRow key={row.language}>
                            <TableCell>{row.language}</TableCell>
                            <TableCell>
                                <Chip
                                    size="small"
                                    color={row.approved ? "success" : "default"}
                                    label={t(
                                        row.approved
                                            ? "messaging.templates.approved"
                                            : "messaging.templates.notApproved"
                                    )}
                                />
                            </TableCell>
                        </TableRow>
                    ))}
                </TableBody>
            </Table>
            <Typography variant="caption" color="text.secondary">
                {t("messaging.templates.approvalHelp")}
            </Typography>
        </>
    )
}

/**
 * The provider's approved template this message is sent with. Without it, the
 * event's binding for the template alias, or the purpose's default, is used.
 */
export const ProviderTemplateInputs: React.FC<InstantMessageTemplateSectionProps> = ({channel}) => {
    const {t} = useTranslation()
    const key = contentKey(channel)
    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 1}}>
            <Typography variant="body2" sx={{fontWeight: 500}}>
                {t("messaging.templates.providerTemplateTitle")}
            </Typography>
            <Typography variant="caption" color="text.secondary">
                {t("messaging.templates.providerTemplateHelp")}
            </Typography>
            <FormStyles.TextInput
                source={`template.${key}.provider_template`}
                label={String(t("messaging.templates.providerTemplate"))}
            />
            <FormStyles.TextInput
                source={`template.${key}.provider_language`}
                label={String(t("messaging.templates.providerLanguage"))}
                helperText={String(t(`messaging.templates.providerLanguageHelp.${channel}`))}
            />
            {channel === EMessageChannel.WHATSAPP ? <ProviderTemplateButtons /> : null}
        </Box>
    )
}

/**
 * The buttons of the WhatsApp provider template this message names, as WhatsApp
 * through Infobip sends them. Without one, the event's binding and its buttons
 * are used.
 */
const ProviderTemplateButtons: React.FC = () => {
    const {t} = useTranslation()
    const {setValue} = useFormContext()
    const source = "template.whatsapp.buttons"
    const buttons = useWatch({name: source}) as ITemplateButton[] | null | undefined
    const purpose = templatePurpose(useWatch({name: "type"}) as string | undefined)
    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 0.5}}>
            <TemplateButtonsInput
                buttons={buttons}
                defaults={defaultTemplateButtons(EMessagingProvider.WHATSAPP_INFOBIP, purpose)}
                disabled={false}
                onChange={(next) => setValue(source, next, {shouldDirty: true})}
            />
            <Typography variant="caption" color="text.secondary">
                {t("messaging.templates.buttonsHelp")}
            </Typography>
        </Box>
    )
}

/** WhatsApp, Viber and Messenger content of a template. */
export const InstantMessageTemplateSection: React.FC<InstantMessageTemplateSectionProps> = ({
    channel,
}) => {
    const {t} = useTranslation()
    const key = contentKey(channel)

    if (channel === EMessageChannel.MESSENGER) {
        return (
            <Box sx={{display: "flex", flexDirection: "column", gap: 2}}>
                <Typography variant="body2" color="text.secondary">
                    {t("messaging.templates.messengerIntro")}
                </Typography>
                <FormStyles.TextInput
                    minRows={3}
                    multiline={true}
                    source={`template.${key}.message`}
                    label={String(t("messaging.templates.messengerMessage"))}
                />
                <Alert severity="info">{t("messaging.templates.messengerWindow")}</Alert>
                <ProviderTemplateInputs channel={channel} />
                <ParametersInput source={`template.${key}.parameters`} />
            </Box>
        )
    }

    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 2}}>
            <Typography variant="body2" color="text.secondary">
                {t(`messaging.templates.intro.${channel}`)}
            </Typography>
            <FormStyles.TextInput
                minRows={3}
                multiline={true}
                source={`template.${key}.message`}
                label={String(
                    t(
                        channel === EMessageChannel.VIBER
                            ? "messaging.templates.viberWording"
                            : "messaging.templates.approvedWording"
                    )
                )}
                helperText={String(
                    t(
                        channel === EMessageChannel.VIBER
                            ? "messaging.templates.viberWordingHelp"
                            : "messaging.templates.approvedWordingHelp"
                    )
                )}
            />
            <ProviderTemplateInputs channel={channel} />
            <ParametersInput source={`template.${key}.parameters`} />
            <ApprovalStatus channel={channel} />
        </Box>
    )
}
