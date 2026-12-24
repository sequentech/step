// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import {styled} from "@mui/material/styles"
import {Box, CircularProgress, IconButton, Tooltip} from "@mui/material"
import {Button, Identifier, useNotify} from "react-admin"
import {useTranslation} from "react-i18next"
import {ArrowBackIosNew, Publish, Visibility} from "@mui/icons-material"
import {Preview} from "@mui/icons-material"

import {DiffView} from "@/components/DiffView"
import {PublishActions} from "./PublishActions"
import {EPublishActionsType, EPublishType} from "./EPublishType"
import {PublishStatus} from "./EPublishStatus"
import {usePublishPermissions} from "./usePublishPermissions"
import PublishExport from "./PublishExport"
import {ETaskExecutionStatus, IChannelButtonInfo} from "@sequentech/ui-core"
import {TaskProgressPanel} from "@/components/TaskProgress"
import {GetTaskByIdQuery} from "@/gql/graphql"
import {ViewTask} from "@/resources/Tasks/ViewTask"
import {useTasksPermissions} from "@/resources/Tasks/useTasksPermissions"
import {formatDateTime} from "@/services/dateTimeFormat"
import {EPublicationStatus} from "@/services/publicationStatus"
import {ETasksExecution} from "@/types/tasksExecution"

const PublishGenerateStyled = {
    Container: styled("div")`
        display: flex;
        flex-direction: column;
        gap: 32px;
        margin-top: -12px;
    `,
    TitleWrapper: styled("div")`
        display: flex;
        flex-direction: row;
        justify-content: space-between;
        align-items: flex-start;
        gap: 8px;
    `,
    // The list toolbar draws a line and its own spacing, which don't fit next to a title
    TitleActions: styled("div")`
        flex: none;
        & .list-actions {
            padding: 0 !important;
        }
        & .list-actions .MuiToolbar-root {
            border-right: 0;
            min-height: 0;
            padding: 0;
        }
    `,
    AccordionHeaderTitle: styled("span")`
        font-family: Roboto;
        font-size: 24px;
        font-weight: 700;
        line-height: 32px;
        letter-spacing: 0px;
        text-align: left;
    `,
    Note: styled("p")`
        margin: 0;
        font-size: 14px;
        line-height: 20px;
        color: #5f6368;
    `,
    Loading: styled("div")`
        display: flex;
        height: 60vh;
        justify-content: center;
        align-items: center;
    `,
    Bottom: styled("div")`
        position: sticky;
        bottom: 0;
        display: flex;
        flex-direction: column;
        gap: 8px;
        padding: 8px 16px;
        width: 100%;
        background-color: #f5f5f5;
    `,
    Actions: styled("div")`
        display: flex;
        justify-content: space-between;
    `,
}

export type TPublishGenerate = {
    ballotPublicationId?: string | Identifier | null
    data: any
    /** Why there are no changes to show, if that's the case */
    pendingStatus?: EPublicationStatus.GENERATING | EPublicationStatus.NOT_GENERATED
    /** The task that generates the ballots, once it's known */
    generationTask?: GetTaskByIdQuery["sequent_backend_tasks_execution"][number]
    /** When the publication was created */
    createdAt?: string | null
    publishType: EPublishType.Election | EPublishType.Event
    readOnly: boolean
    status: PublishStatus
    changingStatus: boolean
    electionId?: string
    onBack: () => void
    onPublish: () => void
    onGenerate: () => void
    electionEventId: string
    fetchAllPublishChanges: () => Promise<void>
    onPreview: (id: string | Identifier) => void
    kioskModeEnabled: IChannelButtonInfo
    onlineModeEnabled: IChannelButtonInfo
    earlyVotingEnabled: IChannelButtonInfo
    telephoneVotingEnabled: IChannelButtonInfo
}

export const PublishGenerate: React.FC<TPublishGenerate> = ({
    ballotPublicationId,
    publishType,
    data,
    pendingStatus,
    generationTask,
    createdAt,
    status,
    changingStatus,
    readOnly,
    onBack = () => null,
    onPublish = () => null,
    onGenerate = () => null,
    fetchAllPublishChanges,
    onPreview = () => null,
    kioskModeEnabled,
    onlineModeEnabled,
    earlyVotingEnabled,
    telephoneVotingEnabled,
}): React.JSX.Element => {
    const {t, i18n} = useTranslation()
    const notify = useNotify()
    const [isTaskOpen, setIsTaskOpen] = useState(false)
    const {canReadTasks} = useTasksPermissions()
    const isGenerating = pendingStatus === EPublicationStatus.GENERATING

    const {
        canReadPublish,
        canWritePublish,
        canPublishCreate,
        canPublishRegenerate,
        canPublishExport,
        canPublishStartVoting,
        canPublishPauseVoting,
        canPublishStopVoting,
        canPublishChanges,
        showPublishPreview,
        showPublishView,
        showPublishButtonBack,
        showPublishColumns,
        showPublishFilters,
    } = usePublishPermissions()

    const onPreviewClick = () => {
        if (ballotPublicationId) {
            onPreview(ballotPublicationId)
        } else {
            notify(t("publish.dialog.error_preview"), {
                type: "error",
            })
        }
    }

    return (
        <Box sx={{flexGrow: 2, flexShrink: 0}}>
            <PublishGenerateStyled.Container>
                <PublishGenerateStyled.TitleWrapper>
                    <Box sx={{display: "flex", flexDirection: "column", gap: "4px"}}>
                        <PublishGenerateStyled.AccordionHeaderTitle>
                            {readOnly ? t("publish.header.viewChange") : t("publish.header.change")}
                        </PublishGenerateStyled.AccordionHeaderTitle>
                        {!readOnly && data && createdAt ? (
                            <PublishGenerateStyled.Note>
                                {t("publish.review.created", {
                                    date: formatDateTime(createdAt, i18n.language),
                                })}
                                {canWritePublish && canPublishRegenerate
                                    ? ` ${t("publish.review.regenerate", {
                                          action: t("publish.action.generate"),
                                      })}`
                                    : null}
                            </PublishGenerateStyled.Note>
                        ) : null}
                    </Box>
                    <PublishGenerateStyled.TitleActions>
                        {readOnly ? (
                            <PublishExport ballotPublicationId={ballotPublicationId} />
                        ) : !isGenerating ? (
                            <PublishActions
                                ballotPublicationId={ballotPublicationId}
                                status={status}
                                publishType={publishType}
                                electionStatus={null}
                                electionPresentation={null}
                                kioskModeEnabled={kioskModeEnabled}
                                onlineModeEnabled={onlineModeEnabled}
                                earlyVotingEnabled={earlyVotingEnabled}
                                telephoneVotingEnabled={telephoneVotingEnabled}
                                changingStatus={changingStatus}
                                onPublish={onPublish}
                                onGenerate={onGenerate}
                                data={data}
                                type={EPublishActionsType.Generate}
                            />
                        ) : null}
                    </PublishGenerateStyled.TitleActions>
                </PublishGenerateStyled.TitleWrapper>

                {isGenerating ? (
                    <Box sx={{display: "flex", flexDirection: "column", gap: "20px"}}>
                        <TaskProgressPanel
                            // The bar stays until the changes themselves can be shown
                            status={ETaskExecutionStatus.IN_PROGRESS}
                            progress={generationTask?.progress}
                            label={String(
                                t(
                                    `tasksScreen.tasksExecution.${ETasksExecution.GENERATE_BALLOT_PUBLICATION}`
                                )
                            )}
                            action={
                                canReadTasks && generationTask ? (
                                    <Tooltip title={String(t("tasksScreen.widget.viewTask"))}>
                                        <IconButton
                                            className="publish-view-task"
                                            aria-label={String(t("tasksScreen.widget.viewTask"))}
                                            onClick={() => setIsTaskOpen(true)}
                                            sx={{color: "brandColor"}}
                                        >
                                            <Visibility />
                                        </IconButton>
                                    </Tooltip>
                                ) : null
                            }
                        />
                        <PublishGenerateStyled.Note>
                            {canWritePublish && canPublishChanges
                                ? t("publish.review.leaveAndPublish", {
                                      history: t("publish.header.history"),
                                  })
                                : t("publish.review.leave")}
                        </PublishGenerateStyled.Note>
                    </Box>
                ) : null}

                {pendingStatus === EPublicationStatus.NOT_GENERATED ? (
                    <PublishGenerateStyled.Note>
                        {t("publish.review.notGenerated")}
                    </PublishGenerateStyled.Note>
                ) : null}

                {!pendingStatus && (data || status === PublishStatus.GeneratedLoading) && (
                    <DiffView
                        currentTitle={
                            readOnly ? t("publish.label.previous") : t("publish.label.current")
                        }
                        diffTitle={
                            readOnly ? t("publish.label.publication") : t("publish.label.diff")
                        }
                        current={data?.previous || null}
                        modify={data?.current || null}
                        fetchAllPublishChanges={fetchAllPublishChanges}
                    />
                )}

                <PublishGenerateStyled.Bottom>
                    <PublishGenerateStyled.Actions>
                        {/* Left container for the back button */}
                        <div>
                            {showPublishButtonBack ? (
                                <Button
                                    onClick={onBack}
                                    label={String(t("publish.action.back"))}
                                    className="publish-back-button"
                                    style={{
                                        backgroundColor: "#eee",
                                        color: "#0f054c",
                                    }}
                                >
                                    <ArrowBackIosNew />
                                </Button>
                            ) : null}
                        </div>

                        {/* Right container for the preview and publish buttons */}
                        <div style={{display: "flex", gap: "8px"}}>
                            {showPublishPreview && showPublishView ? (
                                <Button
                                    onClick={onPreviewClick}
                                    disabled={status !== PublishStatus.Generated || !data}
                                    label={String(t("publish.preview.action"))}
                                    className="publish-preview-button"
                                >
                                    <Preview />
                                </Button>
                            ) : null}

                            {!readOnly && canWritePublish && (
                                <Button
                                    onClick={onPublish}
                                    disabled={status !== PublishStatus.Generated || !data}
                                    label={String(t("publish.action.publish"))}
                                    className="publish-publish-button"
                                    style={{
                                        color: "#fff",
                                    }}
                                >
                                    {status === PublishStatus.PublishedLoading ? (
                                        <CircularProgress size={16} color="inherit" />
                                    ) : (
                                        <Publish />
                                    )}
                                </Button>
                            )}
                        </div>
                    </PublishGenerateStyled.Actions>
                </PublishGenerateStyled.Bottom>
            </PublishGenerateStyled.Container>
            {isTaskOpen && generationTask ? (
                <ViewTask
                    currTaskId={generationTask.id}
                    goBack={() => setIsTaskOpen(false)}
                    isModal
                />
            ) : null}
        </Box>
    )
}
