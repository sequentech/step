// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useEffect, useRef, useState} from "react"
import {Box, Collapse, Divider, TableBody, TableRow, Tooltip} from "@mui/material"
import DownloadIcon from "@mui/icons-material/Download"
import {
    TransparentTable,
    TransparentTableCell,
    WidgetContainer,
    HeaderBox,
    HeaderTitle,
    ProgressBox,
    TypeTypography,
    StyledIconButton,
    LogTypography,
    LogsBox,
    ViewTaskTypography,
    DownloaButton,
} from "./styles/WidgetStyle"
import ExpandMoreIcon from "@mui/icons-material/ExpandMore"
import ExpandLessIcon from "@mui/icons-material/ExpandLess"
import CloseIcon from "@mui/icons-material/Close"
import {Visibility} from "@mui/icons-material"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {ETasksExecution} from "@/types/tasksExecution"
import {StatusChip} from "./StatusChip"
import {TaskProgressBar, TaskProgressMessage} from "./TaskProgress"
import {useTaskProgress} from "@/hooks/useTaskProgress"
import {ETaskProgressState} from "@/services/taskProgress"
import {formatDateTime} from "@/services/dateTimeFormat"
import {IKeysCeremonyLog as ITaskLog} from "@/services/KeyCeremony"
import {useTranslation} from "react-i18next"
import {ViewTask} from "@/resources/Tasks/ViewTask"
import {SettingsContext} from "../providers/SettingsContextProvider"
import {GET_TASK_BY_ID} from "@/queries/GetTaskById"
import {AuthContext} from "@/providers/AuthContextProvider"
import {getTaskRole} from "@/services/Permissions"
import {useQuery} from "@apollo/client"
import {DownloadDocument} from "@/resources/User/DownloadDocument"
import {GetTaskByIdQuery} from "@/gql/graphql"

interface LogTableProps {
    logs: ITaskLog[]
    status: ETaskExecutionStatus
}

export const LogTable: React.FC<LogTableProps> = ({logs, status}) => {
    const {i18n} = useTranslation()
    const isFailed = status === ETaskExecutionStatus.FAILED

    return (
        <TransparentTable className="logs-table">
            <TableBody>
                {logs.map((log, index) => (
                    <TableRow key={index}>
                        <TransparentTableCell
                            className="date-col"
                            isFailed={isFailed && index === logs.length - 1}
                        >
                            {formatDateTime(log.created_date, i18n.language)}
                        </TransparentTableCell>
                        <TransparentTableCell
                            className="log-text"
                            isFailed={isFailed && index === logs.length - 1}
                        >
                            {log.log_text}
                        </TransparentTableCell>
                    </TableRow>
                ))}
            </TableBody>
        </TransparentTable>
    )
}

export interface WidgetProps {
    identifier: string
    type: ETasksExecution
    status: ETaskExecutionStatus
    onClose: (taskId: string) => void
    onSuccess?: () => void
    onFailure?: () => void
    automaticallyDownload?: boolean
    logs?: Array<ITaskLog>
    taskId?: string
}

export const Widget: React.FC<WidgetProps> = ({
    identifier,
    type,
    status,
    onClose,
    onSuccess,
    onFailure,
    automaticallyDownload,
    logs,
    taskId,
}) => {
    const {t} = useTranslation()
    const {globalSettings} = useContext(SettingsContext)
    const {hasRole} = useContext(AuthContext)
    const taskRole = getTaskRole(type, hasRole)
    const [expanded, setExpanded] = useState(false)
    const [openTaskModal, setOpenTaskModal] = useState(false)
    const [exportDocumentId, setExportDocumentId] = useState<string | undefined>(undefined)
    const [downloading, setDownloading] = useState<boolean>(false)
    const [taskDataType, setTaskDataType] = useState<ETasksExecution | undefined>(type)
    const [taskDataStatus, setTaskDataStatus] = useState<ETaskExecutionStatus>(status)
    const [taskDataLogs, setTaskDataLogs] = useState<Array<ITaskLog>>(logs || [])
    const [touchedDownload, setTouchedDownload] = useState(false)
    const logsBox = useRef<HTMLDivElement>(null)

    const initialLog: ITaskLog[] = [
        {created_date: new Date().toISOString(), log_text: "Task started"},
    ]

    const {data: taskData} = useQuery<GetTaskByIdQuery>(GET_TASK_BY_ID, {
        variables: {task_id: taskId},
        skip: !taskId,
        context: taskRole ? {headers: {"x-hasura-role": taskRole}} : undefined,
        pollInterval: [ETaskExecutionStatus.STARTED, ETaskExecutionStatus.IN_PROGRESS].includes(
            taskDataStatus
        )
            ? globalSettings.QUERY_FAST_POLL_INTERVAL_MS
            : globalSettings.QUERY_POLL_INTERVAL_MS,
    })

    // A request refused before it returns a task can only report through `status`.
    // Once there is a task, the polled task status is authoritative.
    useEffect(() => {
        if (!taskId) {
            setTaskDataStatus(status)
        }
    }, [status, taskId])

    useEffect(() => {
        if (taskData && taskData.sequent_backend_tasks_execution.length > 0) {
            const task = taskData.sequent_backend_tasks_execution[0]
            setTaskDataType(task.type as ETasksExecution)
            setTaskDataStatus(task.execution_status as ETaskExecutionStatus)
            setTaskDataLogs(task.logs)
        }
    }, [taskData])

    useEffect(() => {
        if (taskDataStatus === ETaskExecutionStatus.FAILED) {
            setExpanded(true)
            onFailure && onFailure()
        } else if (taskDataStatus === ETaskExecutionStatus.SUCCESS) {
            onSuccess && onSuccess()
            if (touchedDownload) {
                return
            }
            const lastTask = taskData?.sequent_backend_tasks_execution?.[0]
            if (automaticallyDownload && lastTask?.annotations?.document_id) {
                setTouchedDownload(true)
                setDownloading(true)
                setExportDocumentId(lastTask?.annotations?.document_id)
            }
        }
    }, [
        taskDataStatus,
        downloading,
        touchedDownload,
        taskData?.sequent_backend_tasks_execution?.[0]?.annotations?.document_id,
        onFailure,
        onSuccess,
    ])

    // Without this, the line that says what is happening now would be hidden below.
    useEffect(() => {
        if (expanded && logsBox.current) {
            logsBox.current.scrollTop = logsBox.current.scrollHeight
        }
    }, [expanded, taskDataLogs.length])

    const onSetViewTask = (event: React.MouseEvent<HTMLElement>) => {
        event.stopPropagation()
        setOpenTaskModal(!openTaskModal)
    }

    const lastTask = taskData?.sequent_backend_tasks_execution?.[0]
    const progress = useTaskProgress(taskDataStatus, lastTask?.progress)
    const taskName = String(t(`tasksScreen.tasksExecution.${taskDataType || type}`))
    const viewTaskLabel = String(t("tasksScreen.widget.viewTask"))
    const closeLabel = String(t("common.label.close"))
    const logsLabel = String(
        t(expanded ? "tasksScreen.widget.hideLogs" : "tasksScreen.widget.showLogs")
    )
    const logsId = `widget-logs-${identifier}`

    return (
        <>
            <WidgetContainer className="widget-container">
                <HeaderBox className="header-box" onClick={() => setExpanded(!expanded)}>
                    <HeaderTitle>
                        <TypeTypography className="header">
                            {t(`tasksScreen.widget.taskTitle`, {title: taskName})}
                        </TypeTypography>
                        <StatusChip status={taskDataStatus} size="small" />
                    </HeaderTitle>
                    {taskId ? (
                        <Tooltip title={viewTaskLabel}>
                            <StyledIconButton
                                size="small"
                                aria-label={viewTaskLabel}
                                onClick={onSetViewTask}
                            >
                                <Visibility />
                            </StyledIconButton>
                        </Tooltip>
                    ) : null}
                    <Tooltip title={closeLabel}>
                        <StyledIconButton
                            size="small"
                            aria-label={closeLabel}
                            onClick={(event) => {
                                event.stopPropagation()
                                onClose(identifier)
                            }}
                        >
                            <CloseIcon />
                        </StyledIconButton>
                    </Tooltip>
                    <Tooltip title={logsLabel}>
                        <StyledIconButton
                            size="small"
                            aria-label={logsLabel}
                            aria-expanded={expanded}
                            aria-controls={logsId}
                            onClick={(event) => {
                                event.stopPropagation()
                                setExpanded(!expanded)
                            }}
                        >
                            {expanded ? <ExpandMoreIcon /> : <ExpandLessIcon />}
                        </StyledIconButton>
                    </Tooltip>
                </HeaderBox>
                {progress.state !== ETaskProgressState.NONE ? (
                    <TaskProgressBar view={progress} label={taskName} rounded={false} />
                ) : null}
                {progress.summary ? (
                    <ProgressBox>
                        <TaskProgressMessage view={progress} />
                    </ProgressBox>
                ) : null}
                <Collapse id={logsId} in={expanded} unmountOnExit>
                    <Box sx={{display: "flex", flexDirection: "column", padding: "4px 16px 8px"}}>
                        <LogTypography className="logs-title">{t("widget.logs")}</LogTypography>
                        <Divider />
                        <LogsBox className="logs-box" ref={logsBox}>
                            <LogTable
                                logs={taskDataLogs.length > 0 ? taskDataLogs : initialLog}
                                status={taskDataStatus || status}
                            />
                        </LogsBox>
                        <Box sx={{display: "flex", flexDirection: "row-reverse"}}>
                            {taskId ? (
                                <>
                                    <ViewTaskTypography
                                        className="view-icon"
                                        onClick={onSetViewTask}
                                    >
                                        {t("tasksScreen.widget.viewTask") as any}
                                    </ViewTaskTypography>
                                </>
                            ) : null}
                            {taskId &&
                            lastTask?.election_event_id &&
                            lastTask?.annotations?.document_id ? (
                                <DownloaButton
                                    onClick={() => {
                                        setDownloading(true)
                                        setExportDocumentId(lastTask?.annotations?.document_id)
                                    }}
                                    disabled={
                                        downloading ||
                                        lastTask?.execution_status !== ETaskExecutionStatus.SUCCESS
                                    }
                                    label={String(t("tasksScreen.widget.downloadDocument"))}
                                >
                                    <DownloadIcon />
                                </DownloaButton>
                            ) : null}
                        </Box>
                    </Box>
                </Collapse>
            </WidgetContainer>

            {openTaskModal && taskId && (
                <ViewTask
                    currTaskId={taskId}
                    goBack={() => setOpenTaskModal(false)}
                    isModal={true}
                    taskRole={taskRole}
                />
            )}
            {exportDocumentId && downloading && (
                <>
                    <DownloadDocument
                        documentId={(downloading && exportDocumentId) || ""}
                        electionEventId={lastTask?.election_event_id ?? ""}
                        fileName={null}
                        onDownload={() => {
                            setDownloading(false)
                            setExportDocumentId(undefined)
                        }}
                    />
                </>
            )}
        </>
    )
}
