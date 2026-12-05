// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {Box} from "@mui/material"
import React, {useEffect, useState} from "react"
import {styled} from "@mui/material/styles"
import {FontAwesomeIcon} from "@fortawesome/react-fontawesome"
import IconButton from "../IconButton/IconButton"
import Icon from "../Icon/Icon"
import DecorativeIconBox from "../Icon/DecorativeIconBox"
import {useTranslation} from "react-i18next"
import {
    faCheck,
    faCircleQuestion,
    faCopy,
    faTriangleExclamation,
} from "@fortawesome/free-solid-svg-icons"
import theme from "../../services/theme"

const HashContainer = styled(Box)`
    display: flex;
    flex-direction: row;
    padding: 10px 22px;
    color: ${({theme}) => theme.palette.green.dark};
    backgroundcolor: ${({theme}) => theme.palette.green.light};
    gap: 8px;
    border-radius: 4px;
    border: 1px solid ${({theme}) => theme.palette.green.dark};
    align-items: center;
    max-width: 700px;
    margin-right: auto;
    margin-left: auto;
`

const BallotHashText = styled(Box)`
    word-break: break-all;
    text-align: center;
    flex: 1;
    min-width: 0;
`

const HashActions = styled(Box)`
    display: flex;
    flex-direction: row;
    align-items: center;
    flex-shrink: 0;
    margin-left: 8px;
`

const CopyStatus = styled("span")`
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
`

export interface BallotHashCopyLabels {
    copy: string
    copied: string
    error: string
    /**
     * Words to print on the button, "Copy" and then "Copied". With them the button
     * shows its label beside the icon and is a 44 px target; the longer labels above
     * stay its accessible name and what the status line announces.
     */
    short?: {copy: string; copied: string}
}

export interface BallotHashProps {
    hash: string
    onHelpClick?: () => void
    helpButtonLabel?: string
    copyLabels?: BallotHashCopyLabels
}

export enum CopyBallotHashStatus {
    Idle = "idle",
    Copied = "copied",
    Error = "error",
}

const COPY_ICON = {
    idle: faCopy,
    copied: faCheck,
    error: faTriangleExclamation,
}

const LabelledCopyButton = styled("button")(({theme}) => ({
    "display": "inline-flex",
    "alignItems": "center",
    "justifyContent": "center",
    "gap": "8px",
    "minWidth": "44px",
    "minHeight": "44px",
    "margin": 0,
    "padding": "0 16px",
    "border": `1.5px solid ${theme.palette.extraGrey.main}`,
    "borderRadius": "10px",
    "background": theme.palette.white,
    "color": theme.palette.brandColor,
    "font": "inherit",
    "fontSize": "0.9375rem",
    "fontWeight": 700,
    "lineHeight": 1,
    "whiteSpace": "nowrap",
    "cursor": "pointer",
    "transition": "background-color 0.18s, border-color 0.18s, color 0.18s",
    "&:hover": {
        borderColor: theme.palette.brandColor,
    },
    "&:focus-visible": {
        outline: `2px solid ${theme.palette.black}`,
        outlineOffset: "2px",
        boxShadow: `0 0 0 2px ${theme.palette.white}`,
    },
    "& .hash-copy-icon": {
        width: "16px",
        height: "16px",
    },
    // Event CSS is scoped under the portal's wrapper class and may restyle this
    // button at rest and on hover; the copied state has to outrank both to show.
    "&&&&[data-state='copied']": {
        borderColor: theme.palette.brandSuccess,
        background: theme.palette.green.light,
        color: theme.palette.green.dark,
    },
}))

export const copyBallotHash = async (
    hash: string,
    clipboard: Pick<Clipboard, "writeText"> | undefined
): Promise<CopyBallotHashStatus> => {
    if (!clipboard) {
        return CopyBallotHashStatus.Error
    }

    try {
        await clipboard.writeText(hash)
        return CopyBallotHashStatus.Copied
    } catch {
        return CopyBallotHashStatus.Error
    }
}

export const BallotHashCopyButton: React.FC<Pick<BallotHashProps, "hash" | "copyLabels">> = ({
    hash,
    copyLabels,
}) => {
    const [copyStatus, setCopyStatus] = useState(CopyBallotHashStatus.Idle)

    useEffect(() => setCopyStatus(CopyBallotHashStatus.Idle), [hash])

    useEffect(() => {
        if (copyStatus === CopyBallotHashStatus.Idle) {
            return
        }

        const resetTimeout = window.setTimeout(() => setCopyStatus(CopyBallotHashStatus.Idle), 2000)
        return () => window.clearTimeout(resetTimeout)
    }, [copyStatus])

    const handleCopy = async () => {
        setCopyStatus(await copyBallotHash(hash, navigator.clipboard))
    }

    const copyStatusLabel =
        copyLabels?.[copyStatus === CopyBallotHashStatus.Idle ? "copy" : copyStatus]

    if (!copyLabels || !hash) {
        return null
    }

    const status = (
        <CopyStatus
            className="hash-copy-status"
            role="status"
            aria-live="polite"
            aria-atomic="true"
        >
            {copyStatus === CopyBallotHashStatus.Idle ? "" : copyStatusLabel}
        </CopyStatus>
    )

    if (copyLabels.short) {
        return (
            <>
                <LabelledCopyButton
                    type="button"
                    className="hash-copy-button"
                    data-state={copyStatus}
                    aria-label={copyStatusLabel}
                    onClick={handleCopy}
                >
                    <FontAwesomeIcon className="hash-copy-icon" icon={COPY_ICON[copyStatus]} />
                    <span className="hash-copy-label">
                        {copyStatus === CopyBallotHashStatus.Copied
                            ? copyLabels.short.copied
                            : copyLabels.short.copy}
                    </span>
                </LabelledCopyButton>
                {status}
            </>
        )
    }

    return (
        <>
            <IconButton
                buttonClassName="hash-copy-button"
                icon={COPY_ICON[copyStatus]}
                title={copyStatusLabel}
                sx={{
                    "fontSize": "unset",
                    "lineHeight": "unset",
                    "paddingBottom": "2px",
                    "color": theme.palette.customGrey.contrastText,
                    "&:hover": {paddingBottom: "2px"},
                    "&:active": {border: "2px solid transparent"},
                }}
                fontSize="1.125rem"
                onClick={handleCopy}
            />
            {status}
        </>
    )
}

const BallotHash: React.FC<BallotHashProps> = ({
    hash,
    onHelpClick,
    helpButtonLabel,
    copyLabels,
}) => {
    const {t} = useTranslation()

    return (
        <HashContainer className="hash-container">
            <DecorativeIconBox className="hash-check">
                <Icon
                    className="hash-check-icon"
                    icon={faCheck}
                    style={{fontSize: "0.875rem", lineHeight: "unset", paddingBottom: "2px"}}
                />
            </DecorativeIconBox>
            <BallotHashText className="hash-text">
                {t("ballotHash", {ballotId: hash})}
            </BallotHashText>
            <HashActions className="hash-actions">
                <BallotHashCopyButton hash={hash} copyLabels={copyLabels} />
                <IconButton
                    buttonClassName="hash-help-button"
                    icon={faCircleQuestion}
                    title={helpButtonLabel}
                    sx={{
                        fontSize: "unset",
                        lineHeight: "unset",
                        paddingBottom: "2px",
                        color: theme.palette.customGrey.contrastText,
                    }}
                    fontSize="1.125rem"
                    onClick={onHelpClick}
                    ariaLabel={helpButtonLabel || t("a11y.ballotIdHelp")}
                />
            </HashActions>
        </HashContainer>
    )
}

export default BallotHash
