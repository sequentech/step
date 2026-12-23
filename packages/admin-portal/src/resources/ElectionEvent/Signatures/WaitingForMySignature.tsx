// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useHeldReportTitles} from "@/resources/Reports/heldReportRequests"
import React, {useContext, useId, useState} from "react"
import {useTranslation} from "react-i18next"
import {
    Alert,
    Badge,
    Box,
    Button,
    Chip,
    Link,
    CircularProgress,
    Drawer,
    IconButton,
    List,
    ListItem,
    ListItemButton,
    ListItemText,
    Stack,
    Typography,
    Tooltip,
} from "@mui/material"
import CloseIcon from "@mui/icons-material/Close"
import DrawOutlinedIcon from "@mui/icons-material/DrawOutlined"
import UndoIcon from "@mui/icons-material/Undo"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useOptionalSigningRequest} from "@/hooks/useSignedAction"
import type {ISigningRequestContext} from "@/components/signing/SigningProvider"
import {useSigningFormat} from "@/components/signing/format"
import {SigningRequestStatus, type IWaitingSigningRequest} from "@/lib/signing/types"
import {requestStatusKey} from "@/lib/signing/status"
import {
    useListedSignPermissions,
    useScopeNames,
    useSigningEventInfo,
    useWaitingSigningRequests,
} from "./useSigningSettings"
import {useDismissedRequests} from "./dismissedRequests"

const isOpen = (request: IWaitingSigningRequest, now: Date) =>
    !request.expires_at || Date.parse(request.expires_at) > now.getTime()

/**
 * "Waiting for my signature": the event's requests waiting for signatures of
 * the actions the signed-in user may sign, in their Posts, without the
 * Signatures tab. A row opens the signing request panel, with the signing
 * dialog when they haven't signed it yet. Nothing shows without a sign
 * permission whose requests Hasura lists (a trustee signs in their ceremony).
 */
export const WaitingForMySignature: React.FC<{
    electionEventId: string
    presentation?: "button" | "header"
}> = ({electionEventId, presentation = "button"}) => {
    const roles = useListedSignPermissions()
    const signing = useOptionalSigningRequest()
    // Nothing is read for someone who signs nothing listed here.
    return roles.length && signing ? (
        <WaitingList
            electionEventId={electionEventId}
            signing={signing}
            presentation={presentation}
        />
    ) : null
}

const WaitingList: React.FC<{
    electionEventId: string
    signing: ISigningRequestContext
    presentation: "button" | "header"
}> = ({electionEventId, signing, presentation}) => {
    const {t} = useTranslation()
    const {userId} = useContext(AuthContext)
    const {requests, error, reload} = useWaitingSigningRequests(electionEventId)
    const {timeZone} = useSigningEventInfo(electionEventId)
    const format = useSigningFormat(timeZone)
    const {postName, countryName} = useScopeNames(electionEventId, true)
    // A held report's request says which report it holds.
    const heldTitle = useHeldReportTitles(electionEventId)
    const [open, setOpen] = useState(false)
    const [showDismissed, setShowDismissed] = useState(false)
    const titleId = useId()
    // Dismissing only hides a request from this list, for this user.
    const {isDismissed, dismiss, restore} = useDismissedRequests(userId)

    const now = new Date()
    const listed = (requests ?? []).filter((request) => isOpen(request, now))
    const active = listed.filter((request) => !isDismissed(request.id))
    const dismissedCount = listed.length - active.length
    const shown = showDismissed ? listed : active
    const signedByMe = (request: IWaitingSigningRequest) =>
        request.approvals.some((approval) => approval.user_id === userId)
    const toSign = active.filter((request) => !signedByMe(request)).length
    const title = (request: IWaitingSigningRequest) =>
        heldTitle(request.id) ??
        [
            t(`signing.actions.${request.action}.short`),
            request.election_id ? postName(request.election_id) : null,
            request.area_id ? countryName(request.area_id) : null,
        ]
            .filter(Boolean)
            .join(" · ")

    const openList = () => {
        reload()
        setOpen(true)
    }

    const openRequest = (request: IWaitingSigningRequest) => {
        setOpen(false)
        signing.open(request.id, {
            sign: !signedByMe(request),
            eventId: electionEventId,
            onChange: reload,
        })
    }

    return (
        <>
            {presentation === "header" ? (
                <Tooltip title={t("signing.waiting.buttonCount", {count: toSign})}>
                    <IconButton
                        color="primary"
                        size="small"
                        sx={{width: 36, height: 36}}
                        aria-label={t("signing.waiting.buttonCount", {count: toSign})}
                        onClick={openList}
                    >
                        <Badge badgeContent={toSign} color="warning">
                            <DrawOutlinedIcon />
                        </Badge>
                    </IconButton>
                </Tooltip>
            ) : (
                <Button
                    variant="outlined"
                    size="small"
                    onClick={openList}
                    startIcon={
                        <Badge badgeContent={toSign} color="warning">
                            <DrawOutlinedIcon />
                        </Badge>
                    }
                    aria-label={t("signing.waiting.buttonCount", {count: toSign})}
                >
                    {t("signing.waiting.title")}
                </Button>
            )}
            <Drawer
                anchor="right"
                open={open}
                onClose={() => setOpen(false)}
                slotProps={{
                    paper: {
                        "aria-labelledby": titleId,
                        "sx": {width: {xs: "100%", sm: 520}, p: {xs: 2, sm: 3}},
                    },
                }}
            >
                <Stack direction="row" sx={{alignItems: "flex-start", gap: 1}}>
                    <Box sx={{flex: 1, minWidth: 0}}>
                        <Typography id={titleId} variant="h5" component="h2">
                            {t("signing.waiting.title")}
                        </Typography>
                        <Typography color="text.secondary">{t("signing.waiting.intro")}</Typography>
                    </Box>
                    <IconButton
                        onClick={() => setOpen(false)}
                        aria-label={t("signing.waiting.close")}
                    >
                        <CloseIcon />
                    </IconButton>
                </Stack>
                {dismissedCount ? (
                    <Link
                        component="button"
                        type="button"
                        sx={{mt: 1}}
                        onClick={() => setShowDismissed((value) => !value)}
                    >
                        {showDismissed
                            ? t("signing.waiting.hideDismissed")
                            : t("signing.waiting.showDismissed", {count: dismissedCount})}
                    </Link>
                ) : null}
                <Box sx={{mt: 2}}>
                    {error ? (
                        <Alert severity="error">{t("signing.waiting.loadError")}</Alert>
                    ) : requests === null ? (
                        <CircularProgress aria-label={t("common.label.loadingData")} />
                    ) : shown.length === 0 ? (
                        <Typography>{t("signing.waiting.empty")}</Typography>
                    ) : (
                        <List aria-labelledby={titleId} disablePadding>
                            {shown.map((request) => (
                                <ListItem
                                    key={request.id}
                                    disablePadding
                                    secondaryAction={
                                        isDismissed(request.id) ? (
                                            <Tooltip title={t("signing.waiting.restore")}>
                                                <IconButton
                                                    edge="end"
                                                    size="small"
                                                    aria-label={t("signing.waiting.restore")}
                                                    onClick={() => restore(request.id)}
                                                >
                                                    <UndoIcon fontSize="small" />
                                                </IconButton>
                                            </Tooltip>
                                        ) : (
                                            <Tooltip title={t("signing.waiting.dismissHint")}>
                                                <IconButton
                                                    edge="end"
                                                    size="small"
                                                    aria-label={t("signing.waiting.dismiss")}
                                                    onClick={() => dismiss(request.id)}
                                                >
                                                    <CloseIcon fontSize="small" />
                                                </IconButton>
                                            </Tooltip>
                                        )
                                    }
                                >
                                    <ListItemButton
                                        divider
                                        sx={{
                                            pr: 6,
                                            opacity: isDismissed(request.id) ? 0.6 : 1,
                                        }}
                                        onClick={() => openRequest(request)}
                                        data-request={request.id}
                                    >
                                        <ListItemText
                                            primary={title(request)}
                                            primaryTypographyProps={{sx: {fontWeight: 600}}}
                                            secondary={
                                                <>
                                                    <Box
                                                        component="span"
                                                        sx={{fontFamily: "monospace", mr: 1}}
                                                    >
                                                        {request.code}
                                                    </Box>
                                                    {t("signing.requests.statusCount", {
                                                        status: t(
                                                            requestStatusKey(
                                                                SigningRequestStatus.Waiting
                                                            )
                                                        ),
                                                        count: request.approvals.length,
                                                        total: request.required,
                                                    })}
                                                    {request.expires_at ? (
                                                        <Box
                                                            component="span"
                                                            sx={{display: "block"}}
                                                        >
                                                            {t("signing.requests.expires", {
                                                                time: format.dateTime(
                                                                    request.expires_at
                                                                ),
                                                            })}
                                                        </Box>
                                                    ) : null}
                                                </>
                                            }
                                        />
                                        {signedByMe(request) ? (
                                            <Chip
                                                size="small"
                                                color="success"
                                                variant="outlined"
                                                label={t("signing.waiting.signedByYou")}
                                            />
                                        ) : null}
                                    </ListItemButton>
                                </ListItem>
                            ))}
                        </List>
                    )}
                </Box>
            </Drawer>
        </>
    )
}
