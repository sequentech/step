// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {useTranslation} from "react-i18next"
import Alert from "@mui/material/Alert"
import AlertTitle from "@mui/material/AlertTitle"
import {useScreenCapturePolicy, warnsAboutCapture} from "./useScreenCapturePolicy"

/**
 * Tells the voter, on the start screen before the ballot, that the ballot is secret and
 * must not be captured or shown. Part of the page rather than an announcement: a screen reader
 * reaches it in reading order, without interrupting.
 */
export const CaptureNotice: React.FC = () => {
    const {t} = useTranslation()
    const policy = useScreenCapturePolicy()

    if (!warnsAboutCapture(policy)) {
        return null
    }
    return (
        <Alert
            className="capture-notice"
            severity="warning"
            role="note"
            sx={{marginTop: "24px", marginBottom: "8px"}}
        >
            <AlertTitle className="capture-notice-title">
                {t("captureProtection.notice.title")}
            </AlertTitle>
            {t("captureProtection.notice.text")}
        </Alert>
    )
}
