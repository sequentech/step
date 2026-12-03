// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import * as React from "react"
import {useTranslation} from "react-i18next"
import {Box, Tooltip, Typography} from "@mui/material"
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

const visuallyHidden: React.CSSProperties = {
    border: 0,
    clip: "rect(0 0 0 0)",
    height: "1px",
    margin: "-1px",
    overflow: "hidden",
    padding: 0,
    position: "absolute",
    whiteSpace: "nowrap",
    width: "1px",
}

interface VersionProps {
    header?: string
    version: {[key: string]: string}
    /**
     * When set, values longer than this are shown as a prefix plus ellipsis;
     * the full value stays available through a hover/focus tooltip and to
     * screen readers.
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
    const full = version["main"]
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
                {shortened ? (
                    <Tooltip title={full}>
                        <Box
                            className="app-version-value"
                            component="span"
                            tabIndex={0}
                            data-full-value={full}
                        >
                            <span aria-hidden="true">{short}</span>
                            <span style={visuallyHidden}>{full}</span>
                        </Box>
                    </Tooltip>
                ) : (
                    <Box className="app-version-value" component="span">
                        {full}
                    </Box>
                )}
            </Box>
        </StyledVersion>
    )
}

export default Version
