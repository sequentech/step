// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useCallback, useEffect, useState} from "react"
import {useTranslation} from "react-i18next"
import Alert from "@mui/material/Alert"
import Box from "@mui/material/Box"
import GlobalStyles from "@mui/material/GlobalStyles"
import Portal from "@mui/material/Portal"
import Snackbar from "@mui/material/Snackbar"
import Typography from "@mui/material/Typography"
import {styled} from "@mui/material/styles"
import VisibilityOffOutlinedIcon from "@mui/icons-material/VisibilityOffOutlined"
import {EScreenCapturePolicy} from "@sequentech/ui-core"
import {CaptureWatermark} from "./CaptureWatermark"
import {masksBallot, useScreenCapturePolicy, warnsAboutCapture} from "./useScreenCapturePolicy"
import {EWindowLeaveSignals, isFramed, useWindowUse} from "./useWindowUse"

/** Why the voter is reminded that the ballot is secret. */
export enum ECaptureReminder {
    SCREENSHOT = "screenshot",
    PRINT = "print",
    RETURN = "return",
}

interface IReminder {
    kind: ECaptureReminder
    open: boolean
    /** Changes with every reminder, so that a repeated one is announced again. */
    sequence: number
}

export const PRINT_NOTICE_CLASS = "capture-print-notice"

/** The reminder on coming back follows every return to the window, so it is brief. */
const RETURN_REMINDER_MS = 2000

const PRINT_BLOCK_STYLES = `
    @media print {
        body > *:not(.${PRINT_NOTICE_CLASS}) {
            display: none !important;
        }
        .${PRINT_NOTICE_CLASS} {
            display: block !important;
        }
    }
`

const Cover = styled(Box)(({theme}) => ({
    position: "fixed",
    inset: 0,
    zIndex: 2147483647,
    display: "flex",
    flexDirection: "column",
    alignItems: "center",
    justifyContent: "center",
    gap: "16px",
    padding: "24px",
    textAlign: "center",
    backgroundColor: theme.palette.common.white,
    color: theme.palette.text.primary,
}))

const PrintNotice = styled(Typography)`
    display: none;
    padding: 24px;
`

const isPrintScreen = (event: KeyboardEvent): boolean =>
    event.key === "PrintScreen" || event.code === "PrintScreen"

const ASCII_LETTER = /^[a-z]$/i

const isPrintShortcut = (event: KeyboardEvent): boolean => {
    // Ctrl+Shift+P opens a private window in Firefox.
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) {
        return false
    }
    const key = event.key ?? ""
    // The key's position only counts where it doesn't type a Latin letter: on Dvorak, the
    // key in QWERTY's P position types an L.
    return ASCII_LETTER.test(key) ? key.toLowerCase() === "p" : event.code === "KeyP"
}

/** Replaces the screenshot the key may have put on the clipboard, where the browser lets it. */
const clearClipboard = async (): Promise<void> => {
    try {
        await navigator.clipboard?.writeText("")
    } catch {
        // Refused without the focus or the permission; the reminder is shown regardless.
    }
}

/** Hides the ballot while the voter isn't using the window, in a switcher's snapshot too. */
const CaptureCover: React.FC = () => {
    const {t} = useTranslation()
    return (
        <Portal>
            <Cover className="capture-cover" data-testid="capture-cover">
                <VisibilityOffOutlinedIcon
                    className="capture-cover-icon"
                    aria-hidden
                    sx={{fontSize: 48}}
                />
                <Typography className="capture-cover-title" component="p" variant="h5">
                    {t("captureProtection.cover.title")}
                </Typography>
                <Typography className="capture-cover-text" component="p" variant="body1">
                    {t("captureProtection.cover.text")}
                </Typography>
            </Cover>
        </Portal>
    )
}

/** While it is mounted, printing the page prints only a line saying that it isn't allowed. */
const PrintBlock: React.FC = () => {
    const {t} = useTranslation()
    return (
        <>
            <GlobalStyles styles={PRINT_BLOCK_STYLES} />
            {/* A child of the body, the one the print styles leave. */}
            <Portal>
                <PrintNotice className={PRINT_NOTICE_CLASS}>
                    {t("captureProtection.printBlocked")}
                </PrintNotice>
            </Portal>
        </>
    )
}

interface ICaptureReminderProps {
    reminder?: IReminder
    onClose: () => void
}

/** Announced when it appears. It stays until the voter closes it, except the one on coming back. */
const CaptureReminder: React.FC<ICaptureReminderProps> = ({reminder, onClose}) => {
    const {t} = useTranslation()
    if (reminder === undefined) {
        return null
    }
    // Outside the app's root, which an open dialog makes inert: a reminder raised over a
    // dialog is still announced, and its Close button still takes the click.
    return (
        <Portal>
            <Snackbar
                key={reminder.sequence}
                open={reminder.open}
                className="capture-reminder"
                anchorOrigin={{vertical: "top", horizontal: "center"}}
                onClose={(_event, reason) => {
                    // Only the voter's own close or Escape dismisses it, never a click elsewhere.
                    if (reason !== "clickaway") {
                        onClose()
                    }
                }}
            >
                <Alert
                    className="capture-reminder-alert"
                    severity="warning"
                    // Coming back happens on every refocus, so that reminder waits for the
                    // screen reader instead of interrupting it.
                    role={reminder.kind === ECaptureReminder.RETURN ? "status" : "alert"}
                    onClose={onClose}
                    closeText={t("captureProtection.close")}
                >
                    {t(`captureProtection.reminders.${reminder.kind}`)}
                </Alert>
            </Snackbar>
        </Portal>
    )
}

const ActiveCaptureGuard: React.FC<{policy: EScreenCapturePolicy}> = ({policy}) => {
    const masks = masksBallot(policy)
    const [framed] = useState(isFramed)
    // A frame loses the focus whenever the page around it is used, so there only the
    // page being hidden covers the ballot.
    const {inUse, returns} = useWindowUse(
        masks && !framed ? EWindowLeaveSignals.VISIBILITY_AND_FOCUS : EWindowLeaveSignals.VISIBILITY
    )
    const [reminder, setReminder] = useState<IReminder>()

    const remind = useCallback(
        (kind: ECaptureReminder) =>
            setReminder((previous) =>
                // Coming back doesn't replace a reminder the voter hasn't closed yet.
                kind === ECaptureReminder.RETURN &&
                previous?.open &&
                previous.kind !== ECaptureReminder.RETURN
                    ? previous
                    : {kind, open: true, sequence: (previous?.sequence ?? 0) + 1}
            ),
        []
    )
    const closeReminder = useCallback(
        () => setReminder((previous) => previous && {...previous, open: false}),
        []
    )

    useEffect(() => {
        if (returns > 0) {
            remind(ECaptureReminder.RETURN)
        }
    }, [returns, remind])

    useEffect(() => {
        if (reminder?.kind !== ECaptureReminder.RETURN || !reminder.open) {
            return
        }
        const timer = window.setTimeout(closeReminder, RETURN_REMINDER_MS)
        return () => window.clearTimeout(timer)
    }, [reminder, closeReminder])

    useEffect(() => {
        // The operating system takes most PrintScreen presses before the page sees the
        // key going down, so the key coming up is what's heard.
        const onKeyUp = (event: KeyboardEvent) => {
            if (!isPrintScreen(event)) {
                return
            }
            remind(ECaptureReminder.SCREENSHOT)
            if (masks) {
                void clearClipboard()
            }
        }
        const onKeyDown = (event: KeyboardEvent) => {
            if (!masks || !isPrintShortcut(event)) {
                return
            }
            event.preventDefault()
            remind(ECaptureReminder.PRINT)
        }
        window.addEventListener("keyup", onKeyUp, true)
        window.addEventListener("keydown", onKeyDown, true)
        return () => {
            window.removeEventListener("keyup", onKeyUp, true)
            window.removeEventListener("keydown", onKeyDown, true)
        }
    }, [masks, remind])

    return (
        <>
            <CaptureWatermark />
            <CaptureReminder reminder={reminder} onClose={closeReminder} />
            {masks ? <PrintBlock /> : null}
            {masks && !inUse ? <CaptureCover /> : null}
        </>
    )
}

/**
 * The screen-capture deterrents of the event's policy, on a screen that shows the ballot:
 * the watermark and the reminders and, where the policy masks the ballot, the cover and
 * the print block. They deter and remind; a web page can't stop a capture outright.
 */
export const CaptureGuard: React.FC = () => {
    const policy = useScreenCapturePolicy()
    return warnsAboutCapture(policy) ? <ActiveCaptureGuard policy={policy} /> : null
}
