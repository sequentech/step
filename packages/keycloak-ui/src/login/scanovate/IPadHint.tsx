// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import Box from "@mui/material/Box"
import Button from "@mui/material/Button"
import {QRCodeSVG} from "qrcode.react"
import {useState} from "react"
import type {Text} from "./text"

/**
 * A secondary way out after a failed face check: a link that shows the code
 * to start the enrollment on another device (a phone). Nothing when there is
 * no enrollment link to give (`enrollmentStartUrl`). Shown for the device
 * only, never for a check's result, and never in the voter's way.
 */
export function IPadHint({text, startUrl}: {text: Text; startUrl: string | null}) {
    const [open, setOpen] = useState(false)
    if (startUrl === null) return null
    const link = text("scanovateIPadOtherDevice")
    if (!open) {
        return (
            <Box className="auth-actions">
                <Button
                    type="button"
                    variant="text"
                    size="small"
                    onClick={() => setOpen(true)}
                    lang={link.lang}
                    data-testid="other-device-link"
                >
                    {link.text}
                </Button>
            </Box>
        )
    }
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
