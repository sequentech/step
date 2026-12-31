// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {useNotify} from "react-admin"
import {useTranslation} from "react-i18next"
import {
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
import ContentCopyIcon from "@mui/icons-material/ContentCopy"
import DownloadIcon from "@mui/icons-material/Download"
import {downloadTextFile, PEM_MIME_TYPE} from "./browserFiles"
import {IVoteNotificationKeyConfig, IVoteNotificationPublicKey} from "./types"
import {publicKeyFileName} from "./voteNotificationSettings"

const EMPTY_VALUE = "—"

const formatTime = (value: string): string => {
    const date = new Date(value)
    return Number.isNaN(date.getTime()) ? value : date.toLocaleString()
}

interface VoteNotificationKeysTableProps {
    keys: IVoteNotificationKeyConfig[]
    publicKeys: IVoteNotificationPublicKey[]
}

export const VoteNotificationKeysTable: React.FC<VoteNotificationKeysTableProps> = ({
    keys,
    publicKeys,
}) => {
    const {t} = useTranslation()
    const notify = useNotify()

    const copyPublicKey = async (publicKey: IVoteNotificationPublicKey) => {
        try {
            await navigator.clipboard.writeText(publicKey.public_key)
            notify(t("integrationsScreen.voteNotifications.keys.copied"), {type: "success"})
        } catch {
            notify(t("integrationsScreen.voteNotifications.keys.copyError"), {type: "error"})
        }
    }

    if (keys.length === 0) {
        return (
            <Typography variant="body2" color="text.secondary">
                {t("integrationsScreen.voteNotifications.keys.empty")}
            </Typography>
        )
    }

    return (
        <TableContainer>
            <Table size="small">
                <TableHead>
                    <TableRow>
                        <TableCell>{t("integrationsScreen.voteNotifications.keys.kid")}</TableCell>
                        <TableCell>{t("integrationsScreen.voteNotifications.keys.alg")}</TableCell>
                        <TableCell>
                            {t("integrationsScreen.voteNotifications.keys.activeFrom")}
                        </TableCell>
                        <TableCell>
                            {t("integrationsScreen.voteNotifications.keys.fingerprint")}
                        </TableCell>
                        <TableCell>
                            {t("integrationsScreen.voteNotifications.keys.actions")}
                        </TableCell>
                    </TableRow>
                </TableHead>
                <TableBody>
                    {keys.map((key) => {
                        const publicKey = publicKeys.find((candidate) => candidate.kid === key.kid)
                        return (
                            <TableRow key={key.kid}>
                                <TableCell>{key.kid}</TableCell>
                                <TableCell>{key.alg}</TableCell>
                                <TableCell>{formatTime(key.active_from)}</TableCell>
                                <TableCell
                                    sx={{
                                        fontFamily: "monospace",
                                        fontSize: "0.75rem",
                                        wordBreak: "break-all",
                                    }}
                                >
                                    {publicKey?.public_key_sha256 ?? EMPTY_VALUE}
                                </TableCell>
                                <TableCell sx={{whiteSpace: "nowrap"}}>
                                    <Tooltip
                                        title={t("integrationsScreen.voteNotifications.keys.copy")}
                                    >
                                        <span>
                                            <IconButton
                                                size="small"
                                                disabled={!publicKey}
                                                aria-label={t(
                                                    "integrationsScreen.voteNotifications.keys.copy"
                                                )}
                                                onClick={() =>
                                                    publicKey && copyPublicKey(publicKey)
                                                }
                                            >
                                                <ContentCopyIcon fontSize="small" />
                                            </IconButton>
                                        </span>
                                    </Tooltip>
                                    <Tooltip
                                        title={t(
                                            "integrationsScreen.voteNotifications.keys.download"
                                        )}
                                    >
                                        <span>
                                            <IconButton
                                                size="small"
                                                disabled={!publicKey}
                                                aria-label={t(
                                                    "integrationsScreen.voteNotifications.keys.download"
                                                )}
                                                onClick={() =>
                                                    publicKey &&
                                                    downloadTextFile(
                                                        publicKeyFileName(publicKey.kid),
                                                        publicKey.public_key,
                                                        PEM_MIME_TYPE
                                                    )
                                                }
                                            >
                                                <DownloadIcon fontSize="small" />
                                            </IconButton>
                                        </span>
                                    </Tooltip>
                                </TableCell>
                            </TableRow>
                        )
                    })}
                </TableBody>
            </Table>
        </TableContainer>
    )
}
