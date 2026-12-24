// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    GetTaskByIdQuery,
    GetDocumentPasswordQuery,
    Sequent_Backend_Election_Event,
} from "@/gql/graphql"
import React, {useContext, useEffect, useState} from "react"
import DownloadIcon from "@mui/icons-material/Download"
import {useTranslation} from "react-i18next"
import {theme, Dialog} from "@sequentech/ui-essentials"
import {WizardStyles} from "@/components/styles/WizardStyles"
import ExpandMoreIcon from "@mui/icons-material/ExpandMore"
import ArrowBackIosIcon from "@mui/icons-material/ArrowBackIos"
import {Accordion, AccordionSummary, Box, CircularProgress} from "@mui/material"
import Table from "@mui/material/Table"
import TableBody from "@mui/material/TableBody"
import TableCell from "@mui/material/TableCell"
import TableContainer from "@mui/material/TableContainer"
import TableRow from "@mui/material/TableRow"
import Paper from "@mui/material/Paper"
import {Button, Identifier, useNotify} from "react-admin"
import {Logs} from "@/components/Logs"
import {AdminDateTime} from "@/components/AdminDateTime"
import {TaskProgressPanel} from "@/components/TaskProgress"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useLazyQuery, useQuery} from "@apollo/client"
import {GET_TASK_BY_ID} from "@/queries/GetTaskById"
import {isTaskRunning} from "@/services/taskProgress"
import {GET_DOCUMENT_PASSWORD} from "@/queries/DocumentPassword"
import {CancelButton} from "../Tally/styles"
import {useTasksPermissions} from "./useTasksPermissions"
import {DownloadDocument} from "../User/DownloadDocument"
import {DownloaButton} from "@/components/styles/WidgetStyle"
import {ETasksExecution} from "@/types/tasksExecution"
import {IPermissions} from "@/types/keycloak"
import {VoterInformationLetterDocumentAccess} from "./VoterInformationLetterDocumentAccess"

export const statusColor: (status: string) => string = (status) => {
    if (status === ETaskExecutionStatus.STARTED) {
        return theme.palette.warning.light
    } else if (status === ETaskExecutionStatus.IN_PROGRESS) {
        return theme.palette.info.main
    } else if (status === ETaskExecutionStatus.SUCCESS) {
        return theme.palette.brandSuccess
    } else if (status === ETaskExecutionStatus.CANCELLED) {
        return theme.palette.errorColor
    } else {
        return theme.palette.errorColor
    }
}

export interface ViewTaskProps {
    currTaskId: Identifier | String | null
    goBack: () => void
    electionEventRecord?: Sequent_Backend_Election_Event
    isModal?: boolean
    taskRole?: IPermissions
}

export const ViewTask: React.FC<ViewTaskProps> = ({
    currTaskId,
    goBack,
    electionEventRecord,
    isModal = false,
    taskRole,
}) => {
    const {t} = useTranslation()
    const notify = useNotify()
    const [progressExpanded, setProgressExpanded] = useState(true)
    const {globalSettings} = useContext(SettingsContext)
    const [exportDocumentId, setExportDocumentId] = useState<string | undefined>(undefined)
    const [downloading, setDownloading] = useState<boolean>(false)
    const [pdfPassword, setPdfPassword] = useState<string>()
    const [knownStatus, setKnownStatus] = useState<string>()

    const {showTasksBackButton, canReadDocumentPassword} = useTasksPermissions()
    const [getDocumentPassword, {loading: passwordLoading}] =
        useLazyQuery<GetDocumentPasswordQuery>(GET_DOCUMENT_PASSWORD, {
            fetchPolicy: "no-cache",
            context: {
                headers: {
                    "x-hasura-role": IPermissions.DOCUMENT_PASSWORD_READ,
                },
            },
        })

    useEffect(() => {
        setPdfPassword(undefined)
        setExportDocumentId(undefined)
        setDownloading(false)
    }, [currTaskId])

    const getPollInterval = () => {
        if (knownStatus === ETaskExecutionStatus.SUCCESS) {
            // Its document, end date and last logs are stored together with this status
            return 0
        }
        // The workers can retry a failed task, which may then end well
        return !knownStatus || isTaskRunning(knownStatus)
            ? globalSettings.QUERY_FAST_POLL_INTERVAL_MS
            : globalSettings.QUERY_POLL_INTERVAL_MS
    }

    const {data: taskData} = useQuery<GetTaskByIdQuery>(GET_TASK_BY_ID, {
        variables: {task_id: currTaskId},
        skip: !currTaskId,
        context: taskRole ? {headers: {"x-hasura-role": taskRole}} : undefined,
        pollInterval: getPollInterval(),
    })

    const task = taskData?.sequent_backend_tasks_execution[0]

    useEffect(() => setKnownStatus(task?.execution_status), [task?.execution_status])

    if (!task) {
        return <CircularProgress />
    }
    const taskName = task.type ? String(t(`tasksScreen.tasksExecution.${task.type}`)) : ""
    const isVoterInformationLetter = task.type === ETasksExecution.VOTER_INFORMATION_LETTER
    const voterInformationLetterDocumentId = task.annotations?.document_id
    const canAccessVoterInformationLetterDocument =
        isVoterInformationLetter &&
        canReadDocumentPassword &&
        task.execution_status === ETaskExecutionStatus.SUCCESS &&
        Boolean(task.election_event_id) &&
        Boolean(voterInformationLetterDocumentId)
    const canDownloadDocument =
        Boolean(task.election_event_id) &&
        Boolean(voterInformationLetterDocumentId) &&
        (!isVoterInformationLetter || canAccessVoterInformationLetterDocument)

    const revealDocumentPassword = async (): Promise<boolean> => {
        try {
            const {data} = await getDocumentPassword({
                variables: {documentId: String(voterInformationLetterDocumentId)},
            })
            const password = data?.get_document_password?.password
            if (!password) {
                throw new Error("PDF password was not returned")
            }
            setPdfPassword(password)
            return true
        } catch {
            notify(t("tasksScreen.documentAccess.passwordError"), {type: "error"})
            return false
        }
    }

    const downloadDocument = async () => {
        if (!canDownloadDocument || !voterInformationLetterDocumentId) {
            return
        }
        if (isVoterInformationLetter && !pdfPassword && !(await revealDocumentPassword())) {
            return
        }
        setDownloading(true)
        setExportDocumentId(String(voterInformationLetterDocumentId))
    }

    const Content = (
        <>
            <Accordion
                sx={{width: "100%"}}
                expanded={progressExpanded}
                onChange={() => setProgressExpanded(!progressExpanded)}
            >
                <AccordionSummary expandIcon={<ExpandMoreIcon />}>
                    <WizardStyles.AccordionTitle>
                        {t("tasksScreen.taskInformation")}
                    </WizardStyles.AccordionTitle>
                    <WizardStyles.CeremonyStatus
                        sx={{
                            backgroundColor: statusColor(
                                task?.execution_status as ETaskExecutionStatus
                            ),
                            color: theme.palette.background.default,
                        }}
                        label={String(
                            t("tasksScreen.status", {
                                status: task?.execution_status as ETaskExecutionStatus,
                            })
                        )}
                    />
                </AccordionSummary>
                <WizardStyles.AccordionDetails>
                    {task.progress ? (
                        <Box sx={{"marginBottom": "16px", "&:empty": {display: "none"}}}>
                            <TaskProgressPanel
                                status={task.execution_status}
                                progress={task.progress}
                                label={taskName}
                            />
                        </Box>
                    ) : null}
                    <TableContainer component={Paper}>
                        <Table aria-label="task details table">
                            <TableBody>
                                <TableRow>
                                    <TableCell sx={{fontWeight: "500", width: "40%"}}>
                                        {t("tasksScreen.column.type")}
                                    </TableCell>
                                    <TableCell>{taskName}</TableCell>
                                </TableRow>
                                <TableRow>
                                    <TableCell align="left" sx={{fontWeight: "500"}}>
                                        {t("tasksScreen.column.executed_by_user")}
                                    </TableCell>
                                    <TableCell align="left">{task?.executed_by_user}</TableCell>
                                </TableRow>
                                <TableRow>
                                    <TableCell align="left" sx={{fontWeight: "500"}}>
                                        {t("tasksScreen.column.start_at")}
                                    </TableCell>
                                    <TableCell align="left">
                                        <AdminDateTime
                                            value={task?.start_at}
                                            event={electionEventRecord ?? task?.election_event_id}
                                            seconds
                                        />
                                    </TableCell>
                                </TableRow>
                                <TableRow>
                                    <TableCell align="left" sx={{fontWeight: "500"}}>
                                        {t("tasksScreen.column.end_at")}
                                    </TableCell>
                                    <TableCell align="left">
                                        <AdminDateTime
                                            value={task?.end_at}
                                            event={electionEventRecord ?? task?.election_event_id}
                                            seconds
                                        />
                                    </TableCell>
                                </TableRow>
                            </TableBody>
                        </Table>
                    </TableContainer>
                </WizardStyles.AccordionDetails>
            </Accordion>

            {canAccessVoterInformationLetterDocument ? (
                <VoterInformationLetterDocumentAccess
                    taskId={String(task.id)}
                    pdfPassword={pdfPassword}
                    loading={passwordLoading}
                    onReveal={() => void revealDocumentPassword()}
                />
            ) : null}
            <Logs logs={task?.logs} event={electionEventRecord ?? task?.election_event_id} />
        </>
    )

    const downloadAction = canDownloadDocument ? (
        <DownloaButton
            onClick={() => void downloadDocument()}
            disabled={
                downloading ||
                task.execution_status !== ETaskExecutionStatus.SUCCESS ||
                (isVoterInformationLetter && passwordLoading)
            }
            label={String(t("tasksScreen.widget.downloadDocument"))}
            sx={isModal ? undefined : {marginLeft: "auto"}}
        >
            <DownloadIcon />
        </DownloaButton>
    ) : null

    const downloadTrigger = exportDocumentId ? (
        <DownloadDocument
            documentId={exportDocumentId}
            showReportPasswordDialog={
                task.type === ETasksExecution.GENERATE_REPORT ||
                task.type === ETasksExecution.RUN_SIGNED_ACTION
            }
            electionEventId={task.election_event_id ?? ""}
            fileName={null}
            onDownload={() => {
                setDownloading(false)
                setExportDocumentId(undefined)
            }}
        />
    ) : null

    if (isModal) {
        return (
            <Dialog
                open={true}
                variant="info"
                handleClose={goBack}
                title={String(t("tasksScreen.taskInformation"))}
                ok={String(t("tasksScreen.ok"))}
                fullWidth={true}
                maxWidth="md"
                middleActions={downloadAction ? [downloadAction] : undefined}
            >
                <>
                    {Content}
                    {downloadTrigger}
                </>
            </Dialog>
        )
    }

    return (
        <WizardStyles.WizardContainer>
            <WizardStyles.ContentWrapper>
                <WizardStyles.ContentBox>{Content}</WizardStyles.ContentBox>
            </WizardStyles.ContentWrapper>

            <WizardStyles.FooterContainer>
                <WizardStyles.StyledFooter>
                    {showTasksBackButton ? (
                        <CancelButton className="list-actions" onClick={goBack}>
                            <ArrowBackIosIcon />
                            {t("common.label.back")}
                        </CancelButton>
                    ) : null}
                    {downloadAction}
                </WizardStyles.StyledFooter>

                {downloadTrigger}
            </WizardStyles.FooterContainer>
        </WizardStyles.WizardContainer>
    )
}
