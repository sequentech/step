// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {ComponentType, useCallback, useContext, useEffect, useRef, useState} from "react"
import {Alert, AlertTitle, Box, Typography} from "@mui/material"
import {useMutation, useQuery} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {useGetOne, useNotify, useRecordContext, Identifier, useRefresh} from "react-admin"

import {EPublishType} from "./EPublishType"
import {PUBLISH_BALLOT} from "@/queries/PublishBallot"
import {
    PublishStatus,
    ElectionEventStatus,
    MAP_ELECTION_EVENT_STATUS_PUBLISH,
    nextStatus,
} from "./EPublishStatus"
import {GENERATE_BALLOT_PUBLICATION} from "@/queries/GenerateBallotPublication"
import {GET_BALLOT_PUBLICATION_CHANGE} from "@/queries/GetBallotPublicationChanges"
import {GET_TASK_BY_ID} from "@/queries/GetTaskById"
import {EPublicationStatus, getGenerationTaskId} from "@/services/publicationStatus"
import {getLastTaskLog, isTaskRunning} from "@/services/taskProgress"

import {
    PublishBallotMutation,
    Sequent_Backend_Election,
    UpdateEventVotingStatusOutput,
    Sequent_Backend_Election_Event,
    UpdateElectionVotingStatusOutput,
    GenerateBallotPublicationMutation,
    GetBallotPublicationChangesOutput,
    GetTaskByIdQuery,
    Sequent_Backend_Ballot_Publication,
    VotingStatusChannel,
    Sequent_Backend_Tenant,
} from "@/gql/graphql"

import {PublishList} from "./PublishList"
import {PublishGenerate} from "./PublishGenerate"
import {getPublishTabUrl, storePendingReview, takePendingReview} from "./publishReauth"
import {UPDATE_EVENT_VOTING_STATUS} from "@/queries/UpdateEventVotingStatus"
import {UPDATE_ELECTION_VOTING_STATUS} from "@/queries/UpdateElectionVotingStatus"
import {IPermissions} from "@/types/keycloak"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {
    ETaskExecutionStatus,
    EVotingStatus,
    IElectionEventStatus,
    IElectionPresentation,
    IElectionStatus,
    IVotingChannelsConfig,
    IChannelButtonInfo,
} from "@sequentech/ui-core"
import {Dialog} from "@sequentech/ui-essentials"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {convertToNumber} from "@/lib/helpers"
import {EditPreview} from "./EditPreview"
import FormDialog from "@/components/FormDialog"
import {EPublishActions} from "@/types/publishActions"
import {getGraphQLActionErrorMessage} from "@/services/graphqlActionError"

enum ViewMode {
    Edit,
    View,
    List,
}

type TPublish = {
    electionId?: string
    electionEventId: string
    type: EPublishType.Election | EPublishType.Event
    showList?: string
}

const PublishMemo: React.MemoExoticComponent<ComponentType<TPublish>> = React.memo(
    ({electionEventId, electionId, type, showList}: TPublish): React.JSX.Element => {
        const MAX_DIFF_LINES = convertToNumber(process.env.MAX_DIFF_LINES) ?? 500
        const notify = useNotify()
        const {t} = useTranslation()
        const [tenantId] = useTenantStore()
        const [viewMode, setViewMode] = useState<ViewMode>(ViewMode.List)
        const [changingStatus, setChangingStatus] = useState<boolean>(false)
        const [publishStatus, setPublishStatus] = useState<PublishStatus>(PublishStatus.Void)
        const [publicationStatus, setPublicationStatus] = useState<PublishStatus>(
            PublishStatus.Void
        )
        const [open, setOpen] = React.useState(false)
        const [previewPublicationId, setPreviewPublicationId] = useState<
            string | Identifier | null
        >(null)
        const requestEpoch = useRef(0)
        const [ballotPublicationId, setBallotPublicationId] = useState<string | Identifier | null>(
            null
        )
        // The generation task that was started here, and the one that needs no more polling:
        // its end was already handled, or it can't be found
        const [startedTaskId, setStartedTaskId] = useState<string | null>(null)
        const [finishedTaskId, setFinishedTaskId] = useState<string | null>(null)
        // Whether a generation that was started here, or seen running, has not shown its ballots yet
        const isAwaitingGeneration = useRef(false)
        const [publishError, setPublishError] = useState<string | null>(null)
        const {globalSettings} = useContext(SettingsContext)
        const authContext = useContext(AuthContext)
        const {isGoldUser, reauthWithGold} = authContext
        // Publishing needs a recent sign-in with Gold. It's asked for before generating or
        // before opening the review, and only once for the publication on screen.
        const isGoldConfirmed = useRef(false)
        const [reauthPublicationId, setReauthPublicationId] = useState<Identifier | null>(null)
        const canWrite = authContext.isAuthorized(true, tenantId, IPermissions.PUBLISH_WRITE)
        const canRead = authContext.isAuthorized(true, tenantId, IPermissions.PUBLISH_READ)

        const record = useRecordContext<Sequent_Backend_Election_Event | Sequent_Backend_Election>()

        // Used to show the election status
        const [electionStatus, setElectionStatus] = useState<IElectionStatus | null>(null)
        const [electionPresentation, setElectionPresentation] =
            useState<IElectionPresentation | null>(null)

        const refresh = useRefresh()

        const [generateData, setGenerateData] = useState<GetBallotPublicationChangesOutput | null>(
            null
        )

        const [publishBallot] = useMutation<PublishBallotMutation>(PUBLISH_BALLOT)
        const [getBallotPublicationChanges] = useMutation<GetBallotPublicationChangesOutput>(
            GET_BALLOT_PUBLICATION_CHANGE
        )
        const [generateBallotPublication] = useMutation<GenerateBallotPublicationMutation>(
            GENERATE_BALLOT_PUBLICATION
        )
        const [updateStatusEvent, {error: updateStatusEventError}] =
            useMutation<UpdateEventVotingStatusOutput>(UPDATE_EVENT_VOTING_STATUS)
        const [updateStatusElection] = useMutation<UpdateElectionVotingStatusOutput>(
            UPDATE_ELECTION_VOTING_STATUS
        )

        const {data: ballotPublication, refetch} = useGetOne<Sequent_Backend_Ballot_Publication>(
            "sequent_backend_ballot_publication",
            {
                id: ballotPublicationId,
            },
            {
                enabled: !!ballotPublicationId,
            }
        )

        const publication =
            ballotPublication?.id === ballotPublicationId ? ballotPublication : undefined
        // A saved publication knows which task generates its ballots, so its progress can be
        // followed after leaving this page and coming back.
        const taskId =
            startedTaskId ??
            (publication?.is_generated ? undefined : getGenerationTaskId(publication))

        const {data: generationTaskData, loading: isTaskLoading} = useQuery<GetTaskByIdQuery>(
            GET_TASK_BY_ID,
            {
                variables: {task_id: taskId},
                skip: !taskId,
                // Without the network, an old answer could say that the task doesn't exist
                fetchPolicy: "cache-and-network",
                pollInterval:
                    taskId && taskId !== finishedTaskId
                        ? globalSettings.QUERY_FAST_POLL_INTERVAL_MS
                        : 0,
            }
        )

        const resetTask = () => {
            isAwaitingGeneration.current = false
            setStartedTaskId(null)
            setFinishedTaskId(null)
        }

        const openPublication = (id: Identifier, mode: ViewMode.Edit | ViewMode.View) => {
            requestEpoch.current++
            resetTask()
            setViewMode(mode)
            setPublicationStatus(PublishStatus.GeneratedLoading)
            setGenerateData(null)
            setPublishError(null)
            setBallotPublicationId(id)
        }

        /** Opens a saved publication to publish it: it's never published from the list. */
        const onReview = (id: Identifier) => {
            if (!isGoldUser()) {
                setReauthPublicationId(id)
                return
            }
            isGoldConfirmed.current = true
            openPublication(id, ViewMode.Edit)
        }

        /** Signs in again and comes back to the review of the same publication. */
        const reauthAndReview = async (id: Identifier) => {
            storePendingReview({electionEventId, electionId}, String(id))
            await reauthWithGold(getPublishTabUrl(type))
        }

        const onPublish = async () => {
            if (ballotPublicationId && !isGoldConfirmed.current && !isGoldUser()) {
                setReauthPublicationId(ballotPublicationId)
                return
            }
            const epoch = requestEpoch.current
            try {
                if (!ballotPublicationId) {
                    await onGenerate()
                    return
                }

                setPublishError(null)
                setPublicationStatus(PublishStatus.PublishedLoading)

                const {data} = await publishBallot({
                    variables: {
                        electionEventId,
                        ballotPublicationId,
                    },
                })

                if (epoch !== requestEpoch.current) return
                if (data?.publish_ballot?.ballot_publication_id) {
                    setBallotPublicationId(data?.publish_ballot?.ballot_publication_id)
                }

                refetch()
                setViewMode(ViewMode.List)

                notify(t("publish.notifications.published"), {
                    type: "success",
                })

                setPublishError(null)
                setPublicationStatus(PublishStatus.Void)
            } catch (e) {
                if (epoch !== requestEpoch.current) return
                setPublishError(
                    getGraphQLActionErrorMessage(e) ?? t("publish.dialog.error_publish")
                )
                notify(t("publish.dialog.error_publish"), {
                    type: "error",
                })
                refresh()
                setPublicationStatus(generateData ? PublishStatus.Generated : PublishStatus.Void)
            }
        }

        const kioskModeEnabled = () => {
            let status =
                (record?.status as IElectionStatus)?.kiosk_voting_status ??
                EVotingStatus.NOT_STARTED
            let is_channel_enabled =
                (record?.voting_channels as IVotingChannelsConfig)?.kiosk ?? false
            return {
                status,
                is_channel_enabled,
            } as IChannelButtonInfo
        }

        const onlineModeEnabled = () => {
            let status =
                (record?.status as IElectionStatus)?.voting_status ?? EVotingStatus.NOT_STARTED
            let is_channel_enabled =
                (record?.voting_channels as IVotingChannelsConfig)?.online ?? false
            return {
                status,
                is_channel_enabled,
            } as IChannelButtonInfo
        }

        const earlyVotingEnabled = () => {
            let status =
                (record?.status as IElectionStatus)?.early_voting_status ??
                EVotingStatus.NOT_STARTED
            let is_channel_enabled =
                (record?.voting_channels as IVotingChannelsConfig)?.early_voting ?? false
            return {
                status,
                is_channel_enabled,
            } as IChannelButtonInfo
        }

        const telephoneVotingEnabled = () => {
            let status =
                (record?.status as IElectionStatus)?.telephone_voting_status ??
                EVotingStatus.NOT_STARTED
            let is_channel_enabled =
                (record?.voting_channels as IVotingChannelsConfig)?.telephone ?? false
            return {
                status,
                is_channel_enabled,
            } as IChannelButtonInfo
        }

        const onGenerate = async () => {
            const epoch = ++requestEpoch.current
            isGoldConfirmed.current = true
            try {
                setBallotPublicationId(null)
                setPublishError(null)
                setGenerateData(null)
                resetTask()
                isAwaitingGeneration.current = true
                setViewMode(ViewMode.Edit)
                setPublicationStatus(PublishStatus.GeneratedLoading)

                const {data} = await generateBallotPublication({
                    variables: {
                        electionId,
                        electionEventId,
                    },
                })
                if (epoch !== requestEpoch.current) return
                setPublicationStatus(PublishStatus.GeneratedLoading)

                if (data?.generate_ballot_publication?.ballot_publication_id) {
                    setBallotPublicationId(data?.generate_ballot_publication?.ballot_publication_id)
                    setStartedTaskId(data?.generate_ballot_publication?.task_execution?.id ?? null)
                } else {
                    throw "Publication Generation Error"
                }
            } catch (e) {
                if (epoch !== requestEpoch.current) return
                setPublishError(getGraphQLActionErrorMessage(e) ?? t("publish.dialog.error"))
                setBallotPublicationId(null)
                notify(t("publish.dialog.error"), {
                    type: "error",
                })
                setPublicationStatus(PublishStatus.Void)
                setViewMode(ViewMode.Edit)
            }
        }

        const onChangeStatus = (
            electionEventStatus: ElectionEventStatus,
            votingChannel?: VotingStatusChannel[]
        ) => {
            let publishStatus = MAP_ELECTION_EVENT_STATUS_PUBLISH[electionEventStatus]
            let newStatus: PublishStatus = nextStatus(publishStatus)
            handleSetPublishStatus(newStatus)

            if (type === EPublishType.Election) {
                onChangeElectionStatus(electionEventStatus, votingChannel)
            } else if (type === EPublishType.Event) {
                onChangeElectionEventStatus(electionEventStatus, votingChannel)
            }
        }

        const onChangeElectionStatus = async (
            votingStatus: ElectionEventStatus,
            votingChannel?: VotingStatusChannel[]
        ) => {
            try {
                setChangingStatus(true)
                await updateStatusElection({
                    variables: {
                        votingStatus,
                        electionId,
                        electionEventId,
                        votingChannel,
                    },
                })
                // No matter the channel, we need to update the general publish status.
                // That´s used to control the loading icon in the buttons for the transitions.
                handleSetPublishStatus(MAP_ELECTION_EVENT_STATUS_PUBLISH[votingStatus])
                setChangingStatus(false)
                refresh()

                notify(t("publish.notifications.change_status"), {
                    type: "success",
                })
            } catch (e) {
                setChangingStatus(false)
                notify(t("publish.dialog.error_status"), {
                    type: "error",
                })
            }
        }

        const onChangeElectionEventStatus = async (
            electionEventStatus: ElectionEventStatus,
            votingChannel?: VotingStatusChannel[]
        ) => {
            try {
                setChangingStatus(true)
                await updateStatusEvent({
                    variables: {
                        electionEventId,
                        votingStatus: electionEventStatus,
                        votingChannel,
                    },
                })
                handleSetPublishStatus(MAP_ELECTION_EVENT_STATUS_PUBLISH[electionEventStatus])
                setChangingStatus(false)
                refresh()

                notify(t("publish.notifications.change_status"), {
                    type: "success",
                })
            } catch (e) {
                setChangingStatus(false)
                notify(t("publish.dialog.error_status"), {
                    type: "error",
                })
            }
        }

        const fetchAllPublishChanges = useCallback(async () => {
            const epoch = requestEpoch.current
            try {
                const {
                    data: {get_ballot_publication_changes: data},
                } = (await getBallotPublicationChanges({
                    variables: {
                        electionEventId,
                        ballotPublicationId,
                    },
                })) as any
                if (epoch !== requestEpoch.current) return
                setGenerateData(data)
            } catch (error) {
                if (epoch !== requestEpoch.current) return
                setViewMode(ViewMode.List)
                setGenerateData(null)
                setPublicationStatus(PublishStatus.Void)
                notify(t("publish.dialog.error"), {
                    type: "error",
                })
            }
        }, [ballotPublicationId, electionEventId, getBallotPublicationChanges])

        const getPublishChanges = useCallback(async () => {
            const epoch = requestEpoch.current
            try {
                const {
                    data: {get_ballot_publication_changes: data},
                } = (await getBallotPublicationChanges({
                    variables: {
                        electionEventId,
                        ballotPublicationId,
                        limit: MAX_DIFF_LINES / 10,
                    },
                })) as any
                if (epoch !== requestEpoch.current) return
                setGenerateData(data)
            } catch (error) {
                if (epoch !== requestEpoch.current) return
                setViewMode(ViewMode.List)
                setGenerateData(null)
                setPublicationStatus(PublishStatus.Void)
                notify(t("publish.dialog.error"), {
                    type: "error",
                })
            }
        }, [ballotPublicationId, electionEventId, getBallotPublicationChanges])

        const handleSetPublishStatus = useCallback(
            (status: PublishStatus) => {
                if (publishStatus !== PublishStatus.Stopped) {
                    setPublishStatus(status)
                }
            },
            [publishStatus]
        )

        const onPreview = (id: string | Identifier) => {
            setPreviewPublicationId(id)
            setOpen(true)
        }

        const handleCloseEditDrawer = () => {
            setOpen(false)
        }

        /**
         * Checks for any pending actions after the component mounts.
         * If a pending action is found, it executes the action and removes the flag.
         */
        useEffect(() => {
            const executePendingActions = async () => {
                let isGold = isGoldUser()

                if (isGold) {
                    const pendingPublish = sessionStorage.getItem(
                        EPublishActions.PENDING_PUBLISH_ACTION
                    )
                    if (pendingPublish) {
                        onGenerate()
                    }
                }
            }
            const cleanup = () => {
                sessionStorage.removeItem(EPublishActions.PENDING_PUBLISH_ACTION)
            }

            if (electionEventId || electionId) {
                executePendingActions()
                cleanup()
            }
        }, [onChangeStatus, onGenerate])

        /** Reopens the review that was interrupted to sign in again, and nothing else. */
        useEffect(() => {
            if (!electionEventId) {
                return
            }
            const pendingReviewId = takePendingReview({electionEventId, electionId})
            if (pendingReviewId && isGoldUser()) {
                onReview(pendingReviewId)
            }
        }, [electionEventId, electionId])

        useEffect(() => {
            if (showList) {
                requestEpoch.current++
                resetTask()
                setViewMode(ViewMode.List)
                setBallotPublicationId(null)
            }
        }, [showList])

        useEffect(() => {
            if (
                electionEventId &&
                ballotPublicationId &&
                ballotPublication?.id === ballotPublicationId &&
                ballotPublication?.is_generated
            ) {
                getPublishChanges()
            }
        }, [
            ballotPublicationId,
            ballotPublication?.is_generated,
            ballotPublication?.id,
            electionEventId,
            getPublishChanges,
        ])

        // Follows the task that generates the ballots. When it succeeds it refetches the
        // publication once, which then flows into the effect above. When it fails, the task's
        // error stays visible on the publication details.
        const latestTask = generationTaskData?.sequent_backend_tasks_execution?.[0]
        const generationTask = latestTask?.id === taskId ? latestTask : undefined
        // For example, after importing the election event. The row of a task that was just
        // started here may take a moment to appear.
        const isTaskMissing =
            Boolean(generationTaskData && !generationTask && !startedTaskId) &&
            (!isTaskLoading || taskId === finishedTaskId)
        useEffect(() => {
            if (!taskId || taskId === finishedTaskId) {
                return
            }
            if (isTaskMissing) {
                setFinishedTaskId(taskId)
                return
            }
            if (!generationTask) {
                return
            }
            if (isTaskRunning(generationTask.execution_status)) {
                // While loading, this may be an old answer about a task that already ended
                if (!isTaskLoading) {
                    isAwaitingGeneration.current = true
                }
                return
            }
            setFinishedTaskId(taskId)

            if (generationTask.execution_status === ETaskExecutionStatus.SUCCESS) {
                refetch()
                return
            }
            const message = getLastTaskLog(generationTask.logs)

            setPublishError(getGraphQLActionErrorMessage({message}) ?? t("publish.dialog.error"))
            setGenerateData(null)
            setPublicationStatus(PublishStatus.Void)
            if (viewMode === ViewMode.Edit) {
                notify(t("publish.dialog.error_capacity", {message}), {
                    type: "error",
                })
            }
        }, [
            taskId,
            finishedTaskId,
            isTaskMissing,
            isTaskLoading,
            generationTask,
            viewMode,
            notify,
            t,
            refetch,
        ])

        useEffect(() => {
            if (ballotPublicationId) {
                refetch()
            }
        }, [refetch, ballotPublicationId])

        useEffect(() => {
            if (generateData) {
                setPublicationStatus(PublishStatus.Generated)

                if (viewMode === ViewMode.Edit && isAwaitingGeneration.current) {
                    notify(t("publish.notifications.generated"), {
                        type: "success",
                    })
                }
                isAwaitingGeneration.current = false
            }
        }, [t, notify, viewMode, generateData])

        useEffect(() => {
            const status = record?.status as IElectionEventStatus | undefined

            handleSetPublishStatus(
                status?.voting_status
                    ? MAP_ELECTION_EVENT_STATUS_PUBLISH?.[status?.voting_status]
                    : PublishStatus.Void
            )
        }, [updateStatusEventError, handleSetPublishStatus, record])

        useEffect(() => {
            const status = (record?.status as IElectionStatus | null) ?? null
            const presentation = (record?.presentation as IElectionPresentation | null) ?? null

            setElectionStatus(status)
            setElectionPresentation(presentation)
        }, [record])

        /** Why the publication on screen has no changes to show, if that's the case. */
        const getPendingStatus = ():
            | EPublicationStatus.GENERATING
            | EPublicationStatus.NOT_GENERATED
            | undefined => {
            if (publicationStatus !== PublishStatus.GeneratedLoading || publication?.is_generated) {
                return undefined
            }
            if (!ballotPublicationId || startedTaskId) {
                return EPublicationStatus.GENERATING
            }
            if (!publication) {
                return undefined
            }

            return !taskId || isTaskMissing
                ? EPublicationStatus.NOT_GENERATED
                : EPublicationStatus.GENERATING
        }

        return (
            <Box sx={{flexGrow: 2, flexShrink: 0}}>
                {viewMode !== ViewMode.List && publishError ? (
                    <Alert severity="error" onClose={() => setPublishError(null)} sx={{mb: 2}}>
                        <AlertTitle>{t("publish.dialog.error_publish")}</AlertTitle>
                        <Box sx={{whiteSpace: "pre-line"}}>{publishError}</Box>
                    </Alert>
                ) : null}
                {viewMode === ViewMode.List && (
                    <PublishList
                        status={publishStatus}
                        electionStatus={electionStatus}
                        electionPresentation={electionPresentation}
                        canRead={canRead}
                        publishType={type}
                        canWrite={canWrite}
                        kioskModeEnabled={kioskModeEnabled()}
                        onlineModeEnabled={onlineModeEnabled()}
                        earlyVotingEnabled={earlyVotingEnabled()}
                        telephoneVotingEnabled={telephoneVotingEnabled()}
                        changingStatus={changingStatus}
                        electionId={electionId}
                        onGenerate={onGenerate}
                        onChangeStatus={onChangeStatus}
                        electionEventId={electionEventId}
                        onView={(id) => openPublication(id, ViewMode.View)}
                        onFollow={(id) => {
                            isGoldConfirmed.current = false
                            openPublication(id, ViewMode.Edit)
                        }}
                        onReview={onReview}
                        onPreview={onPreview}
                    />
                )}
                {(viewMode === ViewMode.Edit || viewMode === ViewMode.View) && (
                    <PublishGenerate
                        ballotPublicationId={ballotPublicationId}
                        status={publicationStatus}
                        changingStatus={changingStatus}
                        readOnly={viewMode === ViewMode.View}
                        data={generateData}
                        pendingStatus={getPendingStatus()}
                        generationTask={generationTask}
                        createdAt={publication?.created_at}
                        publishType={type}
                        onPublish={onPublish}
                        electionId={electionId}
                        onGenerate={onGenerate}
                        onBack={() => {
                            requestEpoch.current++
                            resetTask()
                            setPublishError(null)
                            refetch()
                            setViewMode(ViewMode.List)
                            setPublicationStatus(PublishStatus.Generated)
                            setGenerateData(null)
                            setBallotPublicationId(null)
                        }}
                        electionEventId={electionEventId}
                        fetchAllPublishChanges={fetchAllPublishChanges}
                        onPreview={onPreview}
                        kioskModeEnabled={kioskModeEnabled()}
                        onlineModeEnabled={onlineModeEnabled()}
                        earlyVotingEnabled={earlyVotingEnabled()}
                        telephoneVotingEnabled={telephoneVotingEnabled()}
                    />
                )}
                <Dialog
                    variant="info"
                    open={reauthPublicationId !== null}
                    title={String(t("publish.dialog.title"))}
                    ok={String(t("publish.dialog.ok"))}
                    cancel={String(t("publish.dialog.ko"))}
                    handleClose={(isConfirmed: boolean) => {
                        if (isConfirmed && reauthPublicationId !== null) {
                            reauthAndReview(reauthPublicationId)
                        }
                        setReauthPublicationId(null)
                    }}
                >
                    <Typography variant="body1">
                        {t("publish.dialog.confirmation", {action: t("publish.action.publish")})}
                    </Typography>
                </Dialog>
                <FormDialog
                    open={open}
                    onClose={handleCloseEditDrawer}
                    title={String(t("publish.dialog.title"))}
                >
                    {open && (
                        <EditPreview
                            key={`${tenantId}/${electionEventId}/${previewPublicationId}`}
                            publicationId={previewPublicationId}
                            electionEventId={electionEventId}
                            close={handleCloseEditDrawer}
                        />
                    )}
                </FormDialog>
            </Box>
        )
    }
)

PublishMemo.displayName = "Publish"

export const Publish = PublishMemo
