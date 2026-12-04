// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import Box from "@mui/material/Box"
import {QRCodeSVG} from "qrcode.react"
import type {Text} from "./text"

/**
 * Why the face check is better done on a phone, and the code that starts the
 * enrollment there. Shown for the device only, never for a check's result.
 */
export function IPadHint({text, startUrl}: {text: Text; startUrl: string}) {
    const lead = text("scanovateIPadLead")
    const label = text("scanovateIPadQrLabel")
    return (
        <>
            <p className="auth-lead" lang={lead.lang}>
                {lead.text}
            </p>
            <Box className="auth-messenger-qr" data-testid="ipad-enrollment-qr">
                <QRCodeSVG
                    value={startUrl}
                    size={176}
                    role="img"
                    aria-label={label.text}
                    lang={label.lang}
                />
            </Box>
        </>
    )
}
