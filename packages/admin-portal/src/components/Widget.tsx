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
    HeaderStatus,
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
import {ProblemList, readProblems} from "@sequentech/ui-essentials"
import {ETasksExecution} from "@/types/tasksExecution"
import {StatusChip} from "./StatusChip"
import {TaskProgressBar, TaskProgressMessage} from "./TaskProgress"
import {useTaskProgress} from "@/hooks/useTaskProgress"
import {ETaskProgressState} from "@/services/taskProgress"
import {IKeysCeremonyLog as ITaskLog} from "@/services/KeyCeremony"
import {useTranslation} from "react-i18next"
import {ViewTask} from "@/resources/Tasks/ViewTask"
import {SettingsContext} from "../providers/SettingsContextProvider"
import {GET_TASK_BY_ID} from "@/queries/GetTaskById"
import {AuthContext} from "@/providers/AuthContextProvider"
import {getTaskRole} from "@/services/Permissions"
import {useQuery} from "@apollo/client"
import {DownloadDocument} from "@/resources/User/DownloadDocument"
import {ReportManifestDownload} from "./ReportManifestDownload"
import {GetTaskByIdQuery} from "@/gql/graphql"
import {useEventZonedFormat} from "@/hooks/useZonedFormat"

interface LogTableProps {
    logs: ITaskLog[]
    status: ETaskExecutionStatus
    /** The task's election event: times show in its primary zone. */
    electionEventId?: string | null
}

export const LogTable: React.FC<LogTableProps> = ({logs, status, electionEventId}) => {
    const isFailed = status === ETaskExecutionStatus.FAILED
    const format = useEventZonedFormat(electionEventId, {seconds: true})

    return (
        <TransparentTable className="logs-table">
            <TableBody>
                {logs.map((log, index) => (
                    <TableRow key={index}>
                        <TransparentTableCell
                            className="date-col"
                            sx={{
                                width: "1%",
                                paddingRight: "12px",
                                whiteSpace: "nowrap",
                            }}
                        >
                            {format.format(log.created_date)}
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

/** The logs scrolled to the latest line, which says what the task does now. */
const LatestLogs: React.FC<LogTableProps> = (props) => {
    const {t} = useTranslation()
    const box = useRef<HTMLDivElement>(null)
    const lines = props.logs.length

    useEffect(() => {
        if (box.current) {
            box.current.scrollTop = box.current.scrollHeight
        }
    }, [lines])

    return (
        // Focusable, so that the older lines can be reached with the keyboard
        <LogsBox
            ref={box}
            className="logs-box"
            role="region"
            aria-label={String(t("widget.logs"))}
            tabIndex={0}
        >
            <LogTable {...props} />
        </LogsBox>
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

    // A task that failed before it started (its request was refused) shows why.
    useEffect(() => {
        if (logs && logs.length > 0) setTaskDataLogs(logs)
    }, [logs])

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

    const onSetViewTask = (event: React.MouseEvent<HTMLElement>) => {
        event.stopPropagation()
        setOpenTaskModal(!openTaskModal)
    }

    const lastTask = taskData?.sequent_backend_tasks_execution?.[0]
    // A refused import says why, one named problem at a time, in the
    // administrator's language — the log line under it is the same in English.
    const problems =
        taskDataStatus === ETaskExecutionStatus.FAILED
            ? readProblems(lastTask?.annotations?.problems)
            : undefined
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
                        <HeaderStatus>
                            <StatusChip status={taskDataStatus} size="small" />
                        </HeaderStatus>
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
                        {problems ? (
                            <Box sx={{mb: 1}} data-testid="widget-problems">
                                <ProblemList report={{problems}} />
                            </Box>
                        ) : null}
                        <LogTypography className="logs-title">{t("widget.logs")}</LogTypography>
                        <Divider />
                        <LatestLogs
                            logs={taskDataLogs.length > 0 ? taskDataLogs : initialLog}
                            status={taskDataStatus || status}
                            electionEventId={lastTask?.election_event_id}
                        />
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
                            {expanded && taskId && lastTask?.election_event_id ? (
                                <ReportManifestDownload
                                    documentId={lastTask?.annotations?.document_id}
                                    electionEventId={lastTask.election_event_id}
                                    disabled={
                                        lastTask?.execution_status !== ETaskExecutionStatus.SUCCESS
                                    }
                                />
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
