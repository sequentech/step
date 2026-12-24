// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Box, LinearProgress} from "@mui/material"
import {styled} from "@mui/material/styles"
import {useTranslation} from "react-i18next"
import {ITaskProgressView, useTaskProgress} from "@/hooks/useTaskProgress"
import {ETaskProgressState} from "@/services/taskProgress"

interface IProgressColors {
    bar: string
    track: string
    text: string
}

const MUTED_TEXT = "#5f6368"
const NORMAL_COLORS: IProgressColors = {bar: "#1976d2", track: "#a7caed", text: MUTED_TEXT}

const PROGRESS_COLORS: Record<ETaskProgressState, IProgressColors> = {
    [ETaskProgressState.NONE]: NORMAL_COLORS,
    [ETaskProgressState.UNREPORTED]: NORMAL_COLORS,
    [ETaskProgressState.RUNNING]: NORMAL_COLORS,
    [ETaskProgressState.STALE]: {bar: "#b26a00", track: "#f3dfc0", text: "#8a4b00"},
    [ETaskProgressState.FAILED]: {bar: "#DC2626", track: "#f6caca", text: "#b01c1c"},
}

export const getProgressTextColor = (state: ETaskProgressState): string =>
    PROGRESS_COLORS[state].text

const StyledBar = styled(LinearProgress, {
    shouldForwardProp: (prop) => prop !== "colors",
})<{colors: IProgressColors}>(({colors}) => ({
    "width": "100%",
    "backgroundColor": colors.track,
    "& .MuiLinearProgress-bar": {
        backgroundColor: colors.bar,
    },
    "@media (prefers-reduced-motion: reduce)": {
        "& .MuiLinearProgress-bar": {
            animation: "none",
            transition: "none",
        },
        "& .MuiLinearProgress-bar1Indeterminate": {
            width: "40%",
        },
        "& .MuiLinearProgress-bar2Indeterminate": {
            display: "none",
        },
    },
}))

const Percentage = styled("span")({
    flex: "none",
    minWidth: 36,
    textAlign: "right",
    fontSize: 14,
    fontWeight: 500,
    color: "#212121",
    fontVariantNumeric: "tabular-nums",
})

interface TaskProgressBarProps {
    view: ITaskProgressView
    /** What is progressing, for people who can't see the bar. */
    label: string
    height?: number
    rounded?: boolean
}

export const TaskProgressBar: React.FC<TaskProgressBarProps> = ({
    view,
    label,
    height = 4,
    rounded = true,
}) => {
    const {state, percentage, percentageText, summary} = view
    // Without a percentage the bar moves; once the task failed, nothing moves any more
    const isMoving = percentage === undefined && state !== ETaskProgressState.FAILED
    const valueText = [percentageText, summary].filter(Boolean).join(", ")

    return (
        <StyledBar
            colors={PROGRESS_COLORS[state]}
            variant={isMoving ? "indeterminate" : "determinate"}
            value={isMoving ? undefined : (percentage ?? 0)}
            aria-label={label}
            aria-valuenow={percentage}
            aria-valuetext={valueText || undefined}
            sx={{height, borderRadius: rounded ? `${height}px` : 0}}
        />
    )
}

/** The message and the percentage in one row. */
export const TaskProgressMessage: React.FC<{view: ITaskProgressView}> = ({view}) => (
    <Box
        className="task-progress-message"
        sx={{
            display: "flex",
            alignItems: "center",
            gap: "12px",
            fontFamily: "fontFamily",
            fontSize: 13,
            lineHeight: "20px",
            color: getProgressTextColor(view.state),
        }}
    >
        <Box component="span" sx={{flex: 1, minWidth: 0, overflowWrap: "anywhere"}}>
            {view.summary}
        </Box>
        {view.percentageText ? <Percentage>{view.percentageText}</Percentage> : null}
    </Box>
)

interface TaskProgressProps {
    status: unknown
    /** The task's `progress` column */
    progress: unknown
    /** The task's name */
    label: string
}

/** Progress for a table cell. Empty once the task finished. */
export const TaskProgressCell: React.FC<TaskProgressProps> = ({status, progress, label}) => {
    const {t} = useTranslation()
    const view = useTaskProgress(status, progress)

    if (view.state === ETaskProgressState.NONE) {
        return null
    }

    if (view.state === ETaskProgressState.UNREPORTED) {
        return (
            <Box
                component="span"
                role="img"
                aria-label={String(t("tasksScreen.progress.unreported"))}
                title={String(t("tasksScreen.progress.unreported"))}
                sx={{color: "#767676"}}
            >
                –
            </Box>
        )
    }

    return (
        <Box
            className="task-progress-cell"
            sx={{
                display: "flex",
                flexDirection: "column",
                gap: "2px",
                minWidth: 200,
                fontFamily: "fontFamily",
            }}
        >
            <Box sx={{display: "flex", alignItems: "center", gap: "10px", minHeight: 20}}>
                <Box sx={{flex: 1, minWidth: 0}}>
                    <TaskProgressBar view={view} label={label} />
                </Box>
                {view.percentageText ? <Percentage>{view.percentageText}</Percentage> : null}
            </Box>
            <Box
                sx={{
                    fontSize: 13,
                    lineHeight: "18px",
                    overflowWrap: "anywhere",
                    color: getProgressTextColor(view.state),
                }}
            >
                {view.summary}
            </Box>
        </Box>
    )
}

interface TaskProgressPanelProps extends TaskProgressProps {
    /** Shown after the percentage, for example an icon that opens the task */
    action?: React.ReactNode
}

/** Progress as a block of its own, with everything known about it. */
export const TaskProgressPanel: React.FC<TaskProgressPanelProps> = ({
    status,
    progress,
    label,
    action,
}) => {
    const view = useTaskProgress(status, progress)

    if (view.state === ETaskProgressState.NONE) {
        return null
    }

    const textColor = getProgressTextColor(view.state)

    return (
        <Box
            className="task-progress-panel"
            sx={{
                display: "flex",
                flexDirection: "column",
                gap: "10px",
                padding: "16px",
                borderRadius: "4px",
                backgroundColor: "#F7F9FE",
                fontFamily: "fontFamily",
            }}
        >
            <Box sx={{display: "flex", alignItems: "center", gap: "16px"}}>
                <Box
                    component="strong"
                    sx={{
                        flex: 1,
                        minWidth: 0,
                        fontSize: 16,
                        lineHeight: "24px",
                        fontWeight: 500,
                        color: "#212121",
                    }}
                >
                    {view.message ?? label}
                </Box>
                {view.percentageText ? (
                    <Box
                        component="strong"
                        sx={{
                            fontSize: 24,
                            lineHeight: "28px",
                            fontWeight: 500,
                            fontVariantNumeric: "tabular-nums",
                            color:
                                view.state === ETaskProgressState.FAILED ? textColor : "brandColor",
                        }}
                    >
                        {view.percentageText}
                    </Box>
                ) : null}
                {action}
            </Box>
            <TaskProgressBar view={view} label={label} height={6} />
            <Box
                sx={{
                    display: "flex",
                    flexWrap: "wrap",
                    justifyContent: "space-between",
                    columnGap: "16px",
                    minHeight: 20,
                    fontSize: 14,
                    lineHeight: "20px",
                    color: textColor,
                }}
            >
                <span>{view.counts}</span>
                <span>{view.updated}</span>
            </Box>
        </Box>
    )
}
