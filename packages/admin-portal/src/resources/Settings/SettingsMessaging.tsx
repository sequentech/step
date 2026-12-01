// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useMemo, useState} from "react"
import {useMutation} from "@apollo/client"
import {useGetOne, useNotify} from "react-admin"
import {useTranslation} from "react-i18next"
import {
    Alert,
    Box,
    Button,
    Chip,
    CircularProgress,
    Drawer,
    IconButton,
    Table,
    TableBody,
    TableCell,
    TableContainer,
    TableHead,
    TableRow,
    Tooltip,
    Typography,
} from "@mui/material"
import AddIcon from "@mui/icons-material/Add"
import CheckCircleOutlineIcon from "@mui/icons-material/CheckCircleOutline"
import DeleteIcon from "@mui/icons-material/Delete"
import EditIcon from "@mui/icons-material/Edit"
import SendIcon from "@mui/icons-material/Send"
import SyncIcon from "@mui/icons-material/Sync"
import VisibilityIcon from "@mui/icons-material/Visibility"
import {ITenantSettings} from "@sequentech/ui-core"
import {ChannelLabel, Dialog} from "@sequentech/ui-essentials"
import {AccountLocalProviderBadge} from "@/components/LocalProviderBadge"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {useMessagingAccounts} from "@/hooks/useMessagingAccounts"
import {IPermissions} from "@/types/keycloak"
import {
    EMessagePurpose,
    EProviderPolicy,
    EReadinessBlocker,
    IMessagingAccount,
    MESSAGE_CHANNELS,
    MESSAGE_PURPOSES,
} from "@/types/messaging"
import {
    accountSenderLabel,
    accountUnsupported,
    checkedForAnotherIdentity,
    ELocalProviderReason,
    localProviderReason,
} from "@/services/messaging"
import {actionRefusalReason, reasonText} from "@/services/messagingReasons"
import {CHECK_MESSAGING_ACCOUNT} from "@/queries/CheckMessagingAccount"
import {DELETE_MESSAGING_ACCOUNT} from "@/queries/DeleteMessagingAccount"
import {accountReadiness} from "./messagingAccountForm"
import {
    ICallbackResult,
    MESSAGING_ACCOUNT_EDITOR_TITLE,
    MessagingAccountEditor,
    formatDate,
} from "./MessagingAccountEditor"
import {MessagingTestDialog} from "./MessagingTestDialog"
import {MessagingTabs} from "./SentMessages/MessagingTabs"
import {MessagingMonthlyVolumes} from "./MessagingMonthlyVolumes"

const WRITE_ROLE = {headers: {"x-hasura-role": IPermissions.MESSAGING_ACCOUNT_WRITE}}

interface IReadinessCellProps {
    ready: boolean
    label: string
    reasons: string[]
}

/** A readiness chip with the reasons it is not ready below it. */
export const ReadinessCell: React.FC<IReadinessCellProps> = ({ready, label, reasons}) => (
    <Box sx={{display: "flex", flexDirection: "column", gap: "2px", alignItems: "flex-start"}}>
        <Chip
            size="small"
            color={ready ? "success" : "default"}
            variant={ready ? "filled" : "outlined"}
            label={label}
        />
        {reasons.map((reason) => (
            <Typography key={reason} variant="caption" color="text.secondary">
                {reason}
            </Typography>
        ))}
    </Box>
)

// The drawer keeps the account's id, never the account: it always shows the
// account as the list last read it (after generating credentials, for one).
type IDrawerState =
    | {kind: "CLOSED"}
    | {kind: "ADD"}
    | {kind: "EDIT"; id: string}
    /** Just created: reopened once the list has it, to show its callback URL. */
    | {kind: "CREATED"; id: string; callback: ICallbackResult}

/** Accounts in channel order, then by name. */
export const sortAccounts = (accounts: IMessagingAccount[]): IMessagingAccount[] =>
    [...accounts].sort(
        (a, b) =>
            MESSAGE_CHANNELS.indexOf(a.channel) - MESSAGE_CHANNELS.indexOf(b.channel) ||
            a.name.localeCompare(b.name)
    )

/** The Accounts tab: the tenant's sending accounts. */
const MessagingAccountList: React.FC = () => {
    const {t, i18n} = useTranslation()
    const notify = useNotify()
    const authContext = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const canWrite = authContext.isAuthorized(true, tenantId, IPermissions.MESSAGING_ACCOUNT_WRITE)
    const {
        accounts: unsorted,
        loading,
        error,
        refetch,
        deployment,
        deploymentUnavailable,
    } = useMessagingAccounts({
        callbackStatus: true,
    })
    const accounts = useMemo(() => sortAccounts(unsorted), [unsorted])
    const forcedLocal = deployment?.provider_policy === EProviderPolicy.FAKE_ONLY
    const simulatedChannels = deployment?.simulated_channels ?? []
    const hasLocalProviderAccounts = accounts.some(
        (account) =>
            localProviderReason(account.sender, deployment ?? account.provider_deployment) ===
            ELocalProviderReason.ACCOUNT
    )
    const {data: tenant} = useGetOne(
        "sequent_backend_tenant",
        {id: tenantId},
        {enabled: !!tenantId}
    )
    const languages =
        (tenant?.settings as ITenantSettings | undefined)?.language_conf?.enabled_language_codes ??
        []
    const [drawer, setDrawer] = useState<IDrawerState>({kind: "CLOSED"})
    const [testing, setTesting] = useState<IMessagingAccount | null>(null)
    const [deleting, setDeleting] = useState<IMessagingAccount | null>(null)
    const [checking, setChecking] = useState<string | null>(null)
    const [checkAccount] = useMutation(CHECK_MESSAGING_ACCOUNT, {context: WRITE_ROLE})
    const [deleteAccount] = useMutation(DELETE_MESSAGING_ACCOUNT, {context: WRITE_ROLE})

    const reload = async () => {
        try {
            await refetch()
        } catch {
            notify(t("messagingAccounts.list.loadError"), {type: "error"})
        }
    }

    const check = async (account: IMessagingAccount) => {
        setChecking(account.id)
        try {
            await checkAccount({variables: {id: account.id}})
            notify(t("messagingAccounts.check.done", {name: account.name}), {type: "info"})
            await reload()
        } catch {
            notify(t("messagingAccounts.check.error", {name: account.name}), {type: "error"})
        } finally {
            setChecking(null)
        }
    }

    const remove = async (account: IMessagingAccount) => {
        try {
            await deleteAccount({variables: {id: account.id}})
            notify(t("messagingAccounts.delete.success"), {type: "success"})
            await reload()
        } catch (error) {
            // Refused while an election event's settings use it: say why.
            const reason = actionRefusalReason(error)
            notify(
                reason
                    ? t("messagingAccounts.delete.refused", {reason: reasonText(t, reason)})
                    : t("messagingAccounts.delete.error"),
                {type: "error"}
            )
        }
    }

    // A new account with a callback is shown again once saved, with its callback URL.
    const created = async (id: string, callback: ICallbackResult | null) => {
        await reload()
        setDrawer(callback ? {kind: "CREATED", id, callback} : {kind: "CLOSED"})
    }
    const drawerAccount =
        drawer.kind === "EDIT" || drawer.kind === "CREATED"
            ? accounts.find((account) => account.id === drawer.id)
            : undefined

    const blockerLabels = (blockers: EReadinessBlocker[]) =>
        blockers.map((blocker) => t(`messaging.blocker.${blocker}`))

    const purposeLabel = (purpose: EMessagePurpose) =>
        purpose === EMessagePurpose.OTP
            ? t("messaging.readiness.readyOtp")
            : t("messaging.readiness.readyNotice")

    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 2, padding: 2}}>
            <Box
                sx={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "flex-start",
                    gap: 2,
                }}
            >
                <Typography variant="body2" color="text.secondary" sx={{flex: 1, minWidth: 0}}>
                    {t("messagingAccounts.description")}
                </Typography>
                {canWrite && (
                    <Button
                        variant="contained"
                        startIcon={<AddIcon />}
                        onClick={() => setDrawer({kind: "ADD"})}
                        sx={{flexShrink: 0}}
                    >
                        {t("messagingAccounts.list.add")}
                    </Button>
                )}
            </Box>

            {forcedLocal && (
                <Alert severity="warning">{t("messaging.providerChoice.forced")}</Alert>
            )}
            {!forcedLocal && simulatedChannels.length > 0 && (
                <Alert severity="warning">
                    {t("messaging.providerChoice.forcedChannels", {
                        channels: new Intl.ListFormat(i18n.language).format(
                            simulatedChannels.map((channel) => t(`messaging.channel.${channel}`))
                        ),
                    })}
                </Alert>
            )}
            {hasLocalProviderAccounts && (
                <Alert severity="warning">{t("messaging.providerChoice.accountsSimulated")}</Alert>
            )}
            {deploymentUnavailable && (
                <Alert severity="warning">{t("messaging.providerChoice.statusUnavailable")}</Alert>
            )}

            {loading && accounts.length === 0 ? (
                <CircularProgress aria-label={t("messagingAccounts.list.loading")} />
            ) : error ? (
                <Typography color="error">{t("messagingAccounts.list.loadError")}</Typography>
            ) : accounts.length === 0 ? (
                <Typography variant="body1">{t("messagingAccounts.list.empty")}</Typography>
            ) : (
                <TableContainer>
                    <Table size="small" aria-label={t("messagingAccounts.list.title")}>
                        <TableHead>
                            <TableRow>
                                <TableCell>{t("messagingAccounts.column.channel")}</TableCell>
                                <TableCell>{t("messagingAccounts.column.name")}</TableCell>
                                <TableCell>{t("messagingAccounts.column.sender")}</TableCell>
                                <TableCell>{t("messagingAccounts.column.provider")}</TableCell>
                                <TableCell>{t("messagingAccounts.column.default")}</TableCell>
                                <TableCell>{t("messaging.readiness.connected")}</TableCell>
                                {MESSAGE_PURPOSES.map((purpose) => (
                                    <TableCell key={purpose}>{purposeLabel(purpose)}</TableCell>
                                ))}
                                <TableCell>{t("messagingAccounts.column.lastCheck")}</TableCell>
                                <TableCell>{t("messagingAccounts.column.actions")}</TableCell>
                            </TableRow>
                        </TableHead>
                        <TableBody>
                            {accounts.map((account) => {
                                const readiness = accountReadiness(account)
                                const unsupported = accountUnsupported(account)
                                return (
                                    <TableRow key={account.id}>
                                        <TableCell>
                                            <ChannelLabel
                                                channel={account.channel}
                                                label={t(`messaging.channel.${account.channel}`)}
                                            />
                                        </TableCell>
                                        <TableCell>
                                            <Box
                                                sx={{
                                                    display: "flex",
                                                    flexDirection: "column",
                                                    alignItems: "flex-start",
                                                    gap: 0.5,
                                                }}
                                            >
                                                <Typography
                                                    variant="body2"
                                                    sx={{overflowWrap: "anywhere"}}
                                                >
                                                    {account.name}
                                                </Typography>
                                                <AccountLocalProviderBadge
                                                    account={account}
                                                    deployment={deployment}
                                                />
                                            </Box>
                                        </TableCell>
                                        <TableCell>
                                            {accountSenderLabel(account.sender) ?? "–"}
                                        </TableCell>
                                        <TableCell>
                                            {t(`messaging.provider.${account.provider}`)}
                                        </TableCell>
                                        <TableCell>
                                            {account.is_default ? (
                                                <CheckCircleOutlineIcon
                                                    color="success"
                                                    titleAccess={t(
                                                        "messagingAccounts.column.isDefault"
                                                    )}
                                                />
                                            ) : null}
                                        </TableCell>
                                        <TableCell>
                                            {unsupported ? (
                                                <ReadinessCell
                                                    ready={false}
                                                    label={t("messaging.readiness.notConnected")}
                                                    reasons={[
                                                        t("messaging.blocker.UNSUPPORTED_PROVIDER"),
                                                    ]}
                                                />
                                            ) : (
                                                <ReadinessCell
                                                    ready={readiness.connected}
                                                    label={
                                                        readiness.connected
                                                            ? t("messaging.readiness.connected")
                                                            : t("messaging.readiness.notConnected")
                                                    }
                                                    reasons={
                                                        checkedForAnotherIdentity(account)
                                                            ? [t("messaging.blocker.UNCHECKED")]
                                                            : !readiness.connected &&
                                                                account.status?.reason
                                                              ? [
                                                                    reasonText(
                                                                        t,
                                                                        account.status.reason
                                                                    ),
                                                                ]
                                                              : []
                                                    }
                                                />
                                            )}
                                        </TableCell>
                                        {MESSAGE_PURPOSES.map((purpose) => {
                                            const {blockers} = readiness.purposes[purpose]
                                            return (
                                                <TableCell key={purpose}>
                                                    <ReadinessCell
                                                        ready={blockers.length === 0}
                                                        label={
                                                            blockers.length === 0
                                                                ? purposeLabel(purpose)
                                                                : t("messaging.readiness.notReady")
                                                        }
                                                        reasons={blockerLabels(blockers)}
                                                    />
                                                </TableCell>
                                            )
                                        })}
                                        <TableCell>
                                            <Typography variant="caption" color="text.secondary">
                                                {account.status?.checked_at
                                                    ? t("messaging.readiness.lastCheck", {
                                                          date: formatDate(
                                                              account.status.checked_at,
                                                              i18n.language
                                                          ),
                                                      })
                                                    : t("messaging.readiness.neverChecked")}
                                            </Typography>
                                        </TableCell>
                                        <TableCell sx={{whiteSpace: "nowrap"}}>
                                            <Tooltip
                                                title={
                                                    canWrite
                                                        ? t("messagingAccounts.action.edit")
                                                        : t("messagingAccounts.action.view")
                                                }
                                            >
                                                <IconButton
                                                    aria-label={
                                                        canWrite
                                                            ? t(
                                                                  "messagingAccounts.action.editNamed",
                                                                  {name: account.name}
                                                              )
                                                            : t(
                                                                  "messagingAccounts.action.viewNamed",
                                                                  {name: account.name}
                                                              )
                                                    }
                                                    onClick={() =>
                                                        setDrawer({kind: "EDIT", id: account.id})
                                                    }
                                                >
                                                    {canWrite ? <EditIcon /> : <VisibilityIcon />}
                                                </IconButton>
                                            </Tooltip>
                                            {canWrite && (
                                                <>
                                                    {unsupported ? null : (
                                                        <>
                                                            <Tooltip
                                                                title={t(
                                                                    "messagingAccounts.action.check"
                                                                )}
                                                            >
                                                                <span>
                                                                    <IconButton
                                                                        aria-label={t(
                                                                            "messagingAccounts.action.checkNamed",
                                                                            {
                                                                                name: account.name,
                                                                            }
                                                                        )}
                                                                        disabled={
                                                                            checking === account.id
                                                                        }
                                                                        onClick={() =>
                                                                            check(account)
                                                                        }
                                                                    >
                                                                        <SyncIcon />
                                                                    </IconButton>
                                                                </span>
                                                            </Tooltip>
                                                            <Tooltip
                                                                title={t(
                                                                    "messagingAccounts.action.test"
                                                                )}
                                                            >
                                                                <IconButton
                                                                    aria-label={t(
                                                                        "messagingAccounts.action.testNamed",
                                                                        {
                                                                            name: account.name,
                                                                        }
                                                                    )}
                                                                    onClick={() =>
                                                                        setTesting(account)
                                                                    }
                                                                >
                                                                    <SendIcon />
                                                                </IconButton>
                                                            </Tooltip>
                                                        </>
                                                    )}
                                                    <Tooltip
                                                        title={t("messagingAccounts.action.delete")}
                                                    >
                                                        <IconButton
                                                            aria-label={t(
                                                                "messagingAccounts.action.deleteNamed",
                                                                {
                                                                    name: account.name,
                                                                }
                                                            )}
                                                            onClick={() => setDeleting(account)}
                                                        >
                                                            <DeleteIcon />
                                                        </IconButton>
                                                    </Tooltip>
                                                </>
                                            )}
                                        </TableCell>
                                    </TableRow>
                                )
                            })}
                        </TableBody>
                    </Table>
                </TableContainer>
            )}

            <Drawer
                anchor="right"
                open={drawer.kind === "ADD" || !!drawerAccount}
                onClose={() => setDrawer({kind: "CLOSED"})}
                slotProps={{
                    paper: {
                        "aria-labelledby": MESSAGING_ACCOUNT_EDITOR_TITLE,
                        "sx": {width: {xs: "100%", md: "44%"}, minWidth: {md: 560}},
                    },
                }}
            >
                {drawer.kind === "ADD" ? (
                    <MessagingAccountEditor
                        key="new"
                        canWrite={canWrite}
                        deployment={deployment}
                        deploymentUnavailable={deploymentUnavailable}
                        onChanged={reload}
                        onCreated={created}
                        onClose={() => setDrawer({kind: "CLOSED"})}
                    />
                ) : null}
                {drawerAccount ? (
                    <MessagingAccountEditor
                        key={drawerAccount.id}
                        account={drawerAccount}
                        canWrite={canWrite}
                        deployment={deployment}
                        deploymentUnavailable={deploymentUnavailable}
                        initialCallback={drawer.kind === "CREATED" ? drawer.callback : undefined}
                        onChanged={reload}
                        onClose={() => setDrawer({kind: "CLOSED"})}
                    />
                ) : null}
            </Drawer>

            {testing && (
                <MessagingTestDialog
                    account={testing}
                    languages={languages}
                    onClose={() => setTesting(null)}
                />
            )}

            <Dialog
                variant="warning"
                open={!!deleting}
                ok={String(t("common.label.delete"))}
                cancel={String(t("common.label.cancel"))}
                title={String(t("messagingAccounts.delete.title"))}
                handleClose={(confirmed: boolean) => {
                    if (confirmed && deleting) {
                        remove(deleting)
                    }
                    setDeleting(null)
                }}
            >
                {t("messagingAccounts.delete.body", {name: deleting?.name ?? ""})}
            </Dialog>
        </Box>
    )
}

/**
 * Settings > Messaging: the accounts and their monthly volumes, and the Sent
 * messages tab where the dev local provider routes answer (`MessagingTabs`).
 */
export const SettingsMessaging: React.FC<{sentMessagesRefreshMs?: number}> = ({
    sentMessagesRefreshMs,
}) => (
    <MessagingTabs
        accounts={
            <>
                <MessagingAccountList />
                <MessagingMonthlyVolumes />
            </>
        }
        refreshMs={sentMessagesRefreshMs}
    />
)
