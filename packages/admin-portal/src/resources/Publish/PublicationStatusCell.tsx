// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Tooltip} from "@mui/material"
import {styled} from "@mui/material/styles"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {useTranslation} from "react-i18next"
import {TaskProgressCell} from "@/components/TaskProgress"
import {getGraphQLActionErrorMessage} from "@/services/graphqlActionError"
import {EPublicationStatus} from "@/services/publicationStatus"
import {getLastTaskLog} from "@/services/taskProgress"
import {ETasksExecution} from "@/types/tasksExecution"
import type {TPublicationTask} from "./usePublicationTasks"

const Tag = styled("span", {
    shouldForwardProp: (prop) => prop !== "tagColor",
})<{tagColor: string}>(({tagColor}) => ({
    display: "inline-flex",
    alignItems: "center",
    height: 22,
    padding: "0 9px",
    border: `1px solid ${tagColor}`,
    borderRadius: 12,
    color: tagColor,
    fontSize: 13,
    whiteSpace: "nowrap",
}))

const MUTED = "#5f6368"

type TTagStatus = Exclude<EPublicationStatus, EPublicationStatus.GENERATING>

const TAGS: Record<TTagStatus, {color: string; label: string}> = {
    [EPublicationStatus.REPLACED]: {color: MUTED, label: "publish.history.replaced"},
    [EPublicationStatus.PUBLISHED]: {color: "#0b7a4b", label: "publish.history.published"},
    [EPublicationStatus.NOT_PUBLISHED]: {color: "#8a4b00", label: "publish.history.notPublished"},
    [EPublicationStatus.FAILED]: {color: "#b01c1c", label: "publish.history.failed"},
    [EPublicationStatus.NOT_GENERATED]: {color: MUTED, label: "publish.history.notGenerated"},
}

interface PublicationStatusCellProps {
    /** Undefined while it isn't known yet */
    status: EPublicationStatus | undefined
    /** The task that makes the ballots, if it's known */
    task?: Pick<TPublicationTask, "progress" | "logs">
}

export const PublicationStatusCell: React.FC<PublicationStatusCellProps> = ({status, task}) => {
    const {t} = useTranslation()

    if (!status) {
        return null
    }

    if (status === EPublicationStatus.GENERATING) {
        return (
            <TaskProgressCell
                // The bar stays until the publication itself says that its ballots are ready
                status={ETaskExecutionStatus.IN_PROGRESS}
                progress={task?.progress}
                label={String(
                    t(`tasksScreen.tasksExecution.${ETasksExecution.GENERATE_BALLOT_PUBLICATION}`)
                )}
            />
        )
    }

    const {color, label} = TAGS[status]
    const text = String(t(label))

    if (status !== EPublicationStatus.FAILED) {
        return <Tag tagColor={color}>{text}</Tag>
    }

    const reason = getGraphQLActionErrorMessage({message: getLastTaskLog(task?.logs)})

    return (
        <Tooltip title={reason ?? String(t("publish.history.failedReason"))} describeChild>
            <Tag tagColor={color} tabIndex={0}>
                {text}
            </Tag>
        </Tooltip>
    )
}
