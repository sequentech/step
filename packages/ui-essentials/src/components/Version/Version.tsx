// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import * as React from "react"
import {useTranslation} from "react-i18next"
import {Box, Button, IconButton as MuiIconButton, Popover, Tooltip, Typography} from "@mui/material"
import VisibilityOutlinedIcon from "@mui/icons-material/VisibilityOutlined"
import {copyBallotHash, CopyBallotHashStatus} from "../BallotHash/BallotHash"
import {styled} from "@mui/material/styles"

/** Visible prefix length for a long release build hash in the portal header. */
export const BUILD_HASH_PREFIX_LENGTH = 12

/**
 * Shortens a release build hash for display: values longer than `length`
 * become their first `length` characters plus an ellipsis. Shorter or empty
 * values are returned unchanged. Only meant for the build/release hash shown
 * next to the version — never for ballot trackers, receipts or verified values.
 */
export const shortBuildHash = (
    value: string | undefined | null,
    length: number = BUILD_HASH_PREFIX_LENGTH
): string => {
    const text = value ?? ""
    return text.length > length ? `${text.slice(0, length)}…` : text
}

interface VersionProps {
    header?: string
    version: {[key: string]: string}
    /**
     * When set, values longer than this are shown as a prefix plus ellipsis,
     * followed by a "Show full hash" button that reveals the exact full value
     * (selectable, with a Copy action). Shorter, placeholder or missing values
     * render as static text.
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

const Version: React.FC<VersionProps> = ({version, header, maxLength}) => {
    const {t} = useTranslation()
    // A missing value is treated as empty so it never counts as "long".
    const full = version["main"] ?? ""
    const short = maxLength === undefined ? full : shortBuildHash(full, maxLength)
    const shortened = short !== full

    return (
        <StyledVersion
            component="div"
            variant="button"
            sx={{display: {xs: "none", sm: "flex"}}}
            className="app-version"
        >
            <Box
                className="app-version-content"
                sx={{width: "100%", display: "flex", flexDirection: "row", alignItems: "center"}}
            >
                <Box
                    className="app-version-label"
                    component="span"
                    sx={{display: {xs: "none", md: "block"}}}
                >
                    {t(header ?? "version.header")}
                </Box>
                <Box className="app-version-value" component="span">
                    {short}
                </Box>
                {shortened ? <FullValueReveal full={full} /> : null}
            </Box>
        </StyledVersion>
    )
}

/**
 * Named, keyboard-operable control that reveals the exact full build hash in a
 * popover: a read-only, pre-selected field (so it can always be copied by hand)
 * plus a Copy button. When the clipboard is unavailable the field stays
 * selected and a message says to copy it manually.
 */
const FullValueReveal: React.FC<{full: string}> = ({full}) => {
    const {t} = useTranslation()
    const idBase = React.useId()
    const popoverId = `${idBase}-full-hash`
    const titleId = `${idBase}-full-hash-title`
    const [anchor, setAnchor] = React.useState<HTMLElement | null>(null)
    const [copyStatus, setCopyStatus] = React.useState(CopyBallotHashStatus.Idle)
    const inputRef = React.useRef<HTMLInputElement | null>(null)
    const open = anchor !== null

    const selectValue = () => {
        inputRef.current?.focus()
        inputRef.current?.select()
    }

    const handleClose = () => {
        setAnchor(null)
        setCopyStatus(CopyBallotHashStatus.Idle)
    }

    const handleCopy = async () => {
        const status = await copyBallotHash(
            full,
            typeof navigator === "undefined" ? undefined : navigator.clipboard
        )
        setCopyStatus(status)
        if (status === CopyBallotHashStatus.Error) {
            selectValue()
        }
    }

    const statusText =
        copyStatus === CopyBallotHashStatus.Copied
            ? t("hash.copied")
            : copyStatus === CopyBallotHashStatus.Error
              ? t("hash.copyUnavailable")
              : ""

    return (
        <>
            <Tooltip title={t("hash.showFull")}>
                <MuiIconButton
                    className="app-version-reveal"
                    size="small"
                    aria-label={t("hash.showFull")}
                    aria-haspopup="dialog"
                    aria-expanded={open}
                    aria-controls={open ? popoverId : undefined}
                    onClick={(event) => setAnchor(event.currentTarget)}
                    sx={{
                        color: "inherit",
                        minWidth: "32px",
                        minHeight: "32px",
                        margin: "-4px -6px -4px 2px",
                    }}
                >
                    <VisibilityOutlinedIcon fontSize="inherit" />
                </MuiIconButton>
            </Tooltip>
            <Popover
                id={popoverId}
                open={open}
                anchorEl={anchor}
                onClose={handleClose}
                anchorOrigin={{vertical: "bottom", horizontal: "right"}}
                transformOrigin={{vertical: "top", horizontal: "right"}}
                slotProps={{
                    paper: {
                        "role": "dialog",
                        "aria-labelledby": titleId,
                        "className": "app-version-full",
                        "sx": {padding: "12px", maxWidth: "min(90vw, 640px)"},
                    },
                }}
            >
                <Typography id={titleId} component="h2" variant="subtitle2" sx={{mb: 1}}>
                    {t("hash.fullTitle")}
                </Typography>
                <Box
                    component="input"
                    ref={inputRef}
                    className="app-version-full-value"
                    readOnly
                    autoFocus
                    value={full}
                    aria-labelledby={titleId}
                    spellCheck={false}
                    onFocus={(event: React.FocusEvent<HTMLInputElement>) => event.target.select()}
                    sx={{
                        width: "100%",
                        minWidth: {sm: "34rem"},
                        fontFamily: "monospace",
                        fontSize: "0.8125rem",
                        padding: "6px 8px",
                        boxSizing: "border-box",
                        userSelect: "all",
                    }}
                />
                <Box
                    sx={{
                        display: "flex",
                        alignItems: "center",
                        gap: "8px",
                        mt: 1,
                        flexWrap: "wrap",
                    }}
                >
                    <Button
                        className="app-version-copy"
                        variant="outlined"
                        size="small"
                        onClick={handleCopy}
                    >
                        {t("hash.copy")}
                    </Button>
                    <Button className="app-version-close" size="small" onClick={handleClose}>
                        {t("hash.close")}
                    </Button>
                    <Box
                        component="span"
                        className="app-version-copy-status"
                        role="status"
                        aria-live="polite"
                        aria-atomic="true"
                        sx={{fontSize: "0.8125rem"}}
                    >
                        {statusText}
                    </Box>
                </Box>
            </Popover>
        </>
    )
}

export default Version
