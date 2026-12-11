// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// What the ballot tracker shows under the record of an audited ballot (v43):
// the ballot was opened only on the voter's device. Its secret never reaches
// the public record, so the tracker decodes nothing; the voter opens it with
// the code on their voting screen, scanned with a ballot verifier.

import React from "react"
import {useTranslation} from "react-i18next"
import {Box, Typography} from "@mui/material"
import {PALETTE, PHONE} from "./trackerStyle"

const CARD_SX = {
    marginTop: "24px",
    padding: "24px",
    border: `1px solid ${PALETTE.border}`,
    borderRadius: "4px",
    backgroundColor: PALETTE.tint,
    [PHONE]: {padding: "20px 16px"},
} as const

export interface ITrackerAuditProps {
    /** The ballot verifier's page that opens an audit code, if there is one. */
    scanUrl?: string
}

export const TrackerAudit: React.FC<ITrackerAuditProps> = ({scanUrl}) => {
    const {t} = useTranslation()
    return (
        <Box component="section" role="status" className="tracker-audit-on-device" sx={CARD_SX}>
            <Typography
                component="h2"
                className="tracker-audit-on-device-title"
                sx={{margin: 0, fontSize: 20, lineHeight: "28px", fontWeight: 700}}
            >
                {t("ballotLocator.audit.onDevice.title")}
            </Typography>
            <Typography
                className="tracker-audit-on-device-text"
                sx={{margin: "8px 0 0", fontSize: 14, lineHeight: "20px", color: PALETTE.muted}}
            >
                {t("ballotLocator.audit.onDevice.text")}
            </Typography>
            {scanUrl ? (
                <Box
                    component="a"
                    className="tracker-audit-scan-link"
                    href={scanUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    sx={{
                        display: "inline-block",
                        marginTop: "12px",
                        fontSize: 14,
                        fontWeight: 500,
                        color: PALETTE.navy,
                    }}
                >
                    {t("ballotLocator.audit.onDevice.link")}
                </Box>
            ) : null}
        </Box>
    )
}
