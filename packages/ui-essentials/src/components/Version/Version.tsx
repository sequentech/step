// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import * as React from "react"
import {useTranslation} from "react-i18next"
import {Box, IconButton as MuiIconButton, Typography} from "@mui/material"
import ContentCopyIcon from "@mui/icons-material/ContentCopy"
import CheckIcon from "@mui/icons-material/Check"
import ErrorOutlineIcon from "@mui/icons-material/ErrorOutline"
import {copyBallotHash, CopyBallotHashStatus} from "../BallotHash/BallotHash"
import {styled} from "@mui/material/styles"

/**
 * Approximate visible width, in characters, of a long release build hash in
 * the portal header. The hash itself is never shortened in the DOM: CSS clips
 * it with an ellipsis at about this width.
 */
export const BUILD_HASH_PREFIX_LENGTH = 12

interface VersionProps {
    header?: string
    version: {[key: string]: string}
    /**
     * When set, values longer than this many characters keep their exact full
     * text in the DOM but are clipped by CSS (overflow hidden + ellipsis) to
     * about this width, followed by a separate Copy button that copies the
     * exact value. Shorter, placeholder or missing values render as static text.
     */
    maxLength?: number
}

const StyledVersion = styled(Typography)<{component?: React.ElementType}>(({theme}) => ({
    boxSizing: "border-box",
    minWidth: "64px",
    minHeight: "44px",
    padding: "6px 12px",
    alignItems: "center",
    borderRadius: "4px",
    color: theme.palette.brandColor,
    backgroundColor: "rgba(255, 255, 255, 0.4)",
}))

const visuallyHidden = {
    position: "absolute",
    width: "1px",
    height: "1px",
    padding: 0,
    margin: "-1px",
    overflow: "hidden",
    clip: "rect(0 0 0 0)",
    whiteSpace: "nowrap",
    border: 0,
} as const

const Version: React.FC<VersionProps> = ({version, header, maxLength}) => {
    const {t} = useTranslation()
    // A missing value is treated as empty so it never counts as "long".
    const full = version["main"] ?? ""
    const truncated = maxLength !== undefined && full.length > maxLength
    const valueRef = React.useRef<HTMLSpanElement | null>(null)

    return (
        <StyledVersion
            component="div"
            variant="button"
            sx={{display: {xs: "none", sm: "flex"}}}
            className="app-version"
        >
            <Box
                className="app-version-content"
                sx={{
                    width: "100%",
                    minWidth: 0,
                    display: "flex",
                    flexDirection: "row",
                    alignItems: "center",
                }}
            >
                <Box
                    className="app-version-label"
                    component="span"
                    sx={{display: {xs: "none", md: "block"}}}
                >
                    {t(header ?? "version.header")}
                </Box>
                <Box
                    className="app-version-value"
                    component="span"
                    ref={valueRef}
                    sx={
                        truncated
                            ? {
                                  display: "block",
                                  flex: "0 1 auto",
                                  minWidth: 0,
                                  maxWidth: `${(maxLength ?? 0) + 1}ch`,
                                  overflow: "hidden",
                                  whiteSpace: "nowrap",
                                  textOverflow: "ellipsis",
                                  // The "button" variant may uppercase; keep the
                                  // hash's exact case so native copy matches it.
                                  textTransform: "none",
                                  userSelect: "text",
                              }
                            : undefined
                    }
                >
                    {full}
                </Box>
                {truncated ? <CopyFullValue full={full} valueRef={valueRef} /> : null}
            </Box>
        </StyledVersion>
    )
}

/**
 * Named, keyboard-operable icon button, outside the selectable hash text, that
 * copies the exact full value. It is shown on hover and keyboard focus, and
 * always on touch (no-hover) devices. If the clipboard is unavailable the hash
 * text is selected so it can be copied by hand.
 */
const CopyFullValue: React.FC<{
    full: string
    valueRef: React.RefObject<HTMLSpanElement | null>
}> = ({full, valueRef}) => {
    const {t} = useTranslation()
    const [copyStatus, setCopyStatus] = React.useState(CopyBallotHashStatus.Idle)

    React.useEffect(() => setCopyStatus(CopyBallotHashStatus.Idle), [full])

    React.useEffect(() => {
        if (copyStatus === CopyBallotHashStatus.Idle) {
            return
        }
        const reset = window.setTimeout(() => setCopyStatus(CopyBallotHashStatus.Idle), 2000)
        return () => window.clearTimeout(reset)
    }, [copyStatus])

    const handleCopy = async () => {
        const status = await copyBallotHash(
            full,
            typeof navigator === "undefined" ? undefined : navigator.clipboard
        )
        setCopyStatus(status)
        if (status === CopyBallotHashStatus.Error && valueRef.current) {
            window.getSelection()?.selectAllChildren(valueRef.current)
        }
    }

    const statusText =
        copyStatus === CopyBallotHashStatus.Copied
            ? t("hash.copied")
            : copyStatus === CopyBallotHashStatus.Error
              ? t("hash.copyUnavailable")
              : ""

    const Icon =
        copyStatus === CopyBallotHashStatus.Copied
            ? CheckIcon
            : copyStatus === CopyBallotHashStatus.Error
              ? ErrorOutlineIcon
              : ContentCopyIcon

    return (
        <>
            <MuiIconButton
                className="app-version-copy"
                size="small"
                aria-label={t("hash.copy")}
                onClick={handleCopy}
                sx={{
                    "color": "inherit",
                    "flex": "0 0 auto",
                    "minWidth": "32px",
                    "minHeight": "32px",
                    "margin": "-4px -6px -4px 2px",
                    "userSelect": "none",
                    "opacity": copyStatus === CopyBallotHashStatus.Idle ? 0 : 1,
                    "transition": "opacity 120ms",
                    ".app-version:hover &, &:focus, &:focus-visible, &.Mui-focusVisible": {
                        opacity: 1,
                    },
                    "&.Mui-focusVisible": {
                        outline: "2px solid currentColor",
                        outlineOffset: "1px",
                    },
                    "@media (hover: none)": {opacity: 1},
                }}
            >
                <Icon fontSize="inherit" />
            </MuiIconButton>
            <Box
                component="span"
                className="app-version-copy-status"
                role="status"
                aria-live="polite"
                aria-atomic="true"
                sx={visuallyHidden}
            >
                {statusText}
            </Box>
        </>
    )
}

export default Version
