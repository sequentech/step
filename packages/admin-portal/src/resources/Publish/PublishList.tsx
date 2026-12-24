// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {ReactElement, ReactNode, useState, useContext, useEffect, useCallback} from "react"
import {useTranslation} from "react-i18next"
import {Add, Visibility, Preview, Publish} from "@mui/icons-material"
import {Dialog} from "@sequentech/ui-essentials"
import {Box, Typography, Button, DialogContent, DialogActions, Chip} from "@mui/material"
import {isDesignPublishedOnly} from "./designReviewState"
import {EPublishActions} from "@/types/publishActions"

import {
    List,
    TextField,
    FunctionField,
    Identifier,
    TextInput,
    BooleanInput,
    DatagridConfigurable,
    WrapperField,
    useListContext,
} from "react-admin"

import {ElectionEventStatus, PublishStatus} from "./EPublishStatus"
import {PublishActions} from "./PublishActions"
import {EPublishActionsType, EPublishType} from "./EPublishType"
import {HeaderTitle} from "@/components/HeaderTitle"
import {ResourceListStyles} from "@/components/styles/ResourceListStyles"
import {Action, ActionsColumn} from "@/components/ActionButons"
import {ResetFilters} from "@/components/ResetFilters"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {Sequent_Backend_Ballot_Publication, VotingStatusChannel} from "@/gql/graphql"
import {IElectionPresentation, IElectionStatus, IChannelButtonInfo} from "@sequentech/ui-core"
import {usePublishPermissions} from "./usePublishPermissions"
import {ThreeStateDatagridHeader} from "@/components/ThreeStateDatagridHeader"
import {AdminDateField} from "@/components/AdminDateTime"
import {EPublicationStatus} from "@/services/publicationStatus"
import {PublicationStatusCell} from "./PublicationStatusCell"
import {getPublishTabUrl} from "./publishReauth"
import {usePublicationTasks} from "./usePublicationTasks"

const OMIT_FIELDS: string[] = []

/**
 * The list with no publication: react-admin then shows this instead of the
 * list and its toolbar, so the voting status row comes along, as voting
 * may be open with no publication on this tab (meta#15766).
 */
const EmptyWithStatus: React.FC<{statusActions: ReactElement; children: ReactNode}> = ({
    statusActions,
    children,
}) => (
    <Box sx={{width: "100%"}}>
        {statusActions}
        {children}
    </Box>
)

const filters: Array<ReactElement> = [
    <TextInput source="id" key={0} />,
    <BooleanInput source="is_generated" key={1} />,
]

interface PublishHistoryProps {
    electionEventId: number | string | undefined
    publishType: EPublishType.Election | EPublishType.Event
    /** Opens a publication to look at it */
    onView: (id: Identifier) => void
    /** Opens a publication whose ballots are being generated, to publish it once they are ready */
    onFollow: (id: Identifier) => void
    /** Opens a publication that is ready, to publish it */
    onReview: (id: Identifier) => void
    onPreview: (id: Identifier) => void
}

export const PublishHistory: React.FC<PublishHistoryProps> = ({
    electionEventId,
    publishType,
    onView,
    onFollow,
    onReview,
    onPreview,
}) => {
    const {t} = useTranslation()
    const {canWritePublish, canPublishChanges, showPublishPreview, showPublishView} =
        usePublishPermissions(publishType)
    const canPublish = canWritePublish && canPublishChanges
    const {data, refetch} = useListContext<Sequent_Backend_Ballot_Publication>()
    const {getTask, getStatus} = usePublicationTasks(electionEventId, data, refetch)

    const isGenerating = (publication: unknown) =>
        getStatus(publication as Sequent_Backend_Ballot_Publication) ===
        EPublicationStatus.GENERATING
    // Without ballots there is nothing to preview
    const hasBallots = (publication: unknown) => {
        const status = getStatus(publication as Sequent_Backend_Ballot_Publication)
        return (
            status !== undefined &&
            ![
                EPublicationStatus.GENERATING,
                EPublicationStatus.FAILED,
                EPublicationStatus.NOT_GENERATED,
            ].includes(status)
        )
    }

    const actions: Action[] = [
        {
            key: "view",
            label: String(t("publish.header.viewChange")),
            icon: <Visibility className="publish-visibility-icon" />,
            action: onView,
            showAction: (_id, publication) =>
                showPublishView && !(canPublish && isGenerating(publication)),
        },
        {
            key: "follow",
            label: String(t("publish.header.viewChange")),
            icon: <Visibility className="publish-visibility-icon" />,
            action: onFollow,
            showAction: (_id, publication) =>
                showPublishView && canPublish && isGenerating(publication),
        },
        {
            key: "preview",
            label: String(t("publish.preview.action")),
            icon: <Preview className="publish-preview-icon" />,
            action: onPreview,
            showAction: (_id, publication) => showPublishPreview && hasBallots(publication),
        },
        {
            key: "publish",
            label: String(t("publish.history.publishThese")),
            icon: <Publish className="publish-publish-icon" />,
            action: onReview,
            showAction: (_id, publication) =>
                canPublish &&
                getStatus(publication as Sequent_Backend_Ballot_Publication) ===
                    EPublicationStatus.NOT_PUBLISHED,
        },
    ]

    return (
        <DatagridConfigurable
            header={ThreeStateDatagridHeader}
            omit={OMIT_FIELDS}
            bulkActionButtons={false}
        >
            <TextField source="id" />
            <FunctionField<Sequent_Backend_Ballot_Publication>
                label={String(t("publish.history.status"))}
                render={(publication) => (
                    <PublicationStatusCell
                        status={getStatus(publication)}
                        task={getTask(publication)}
                    />
                )}
            />
            <AdminDateField source="published_at" seconds />
            {/* Design Publish: the signed design, never for voting. */}
            <FunctionField<Sequent_Backend_Ballot_Publication>
                label={String(t("publish.designReview.listColumn"))}
                render={(publication) =>
                    isDesignPublishedOnly(publication) ? (
                        <Chip
                            size="small"
                            color="warning"
                            variant="outlined"
                            label={t("publish.designReview.designPublishedTitle")}
                        />
                    ) : null
                }
            />
            <AdminDateField source="created_at" seconds />
            <WrapperField label={String(t("common.label.actions"))}>
                <Box sx={{whiteSpace: "nowrap"}}>
                    <ActionsColumn actions={actions} />
                </Box>
            </WrapperField>
        </DatagridConfigurable>
    )
}

type TPublishList = {
    status: PublishStatus
    electionStatus: IElectionStatus | null
    electionPresentation: IElectionPresentation | null
    electionId?: number | string
    electionEventId: number | string | undefined
    canRead: boolean
    canWrite: boolean
    kioskModeEnabled: IChannelButtonInfo
    onlineModeEnabled: IChannelButtonInfo
    earlyVotingEnabled: IChannelButtonInfo
    telephoneVotingEnabled: IChannelButtonInfo
    changingStatus: boolean
    publishType: EPublishType.Election | EPublishType.Event
    onGenerate: () => void
    onChangeStatus: (status: ElectionEventStatus, votingChannel?: VotingStatusChannel[]) => void
    /** Initializes voting at the Post; election level only. */
    onInitialize?: () => void
    initializing?: boolean
    perCountryInitialization?: boolean
    initializationReportPolicy?: import("@sequentech/ui-core").EInitializeReportPolicy
    /** The event's own controls, on its toolbar; event level only (meta#15804). */
    eventActions?: ReactNode
} & Omit<PublishHistoryProps, "electionEventId" | "publishType">

export const PublishList: React.FC<TPublishList> = ({
    status,
    publishType,
    canWrite,
    electionStatus,
    electionPresentation,
    electionId,
    electionEventId,
    kioskModeEnabled,
    onlineModeEnabled,
    earlyVotingEnabled,
    telephoneVotingEnabled,
    changingStatus,
    onGenerate = () => null,
    onChangeStatus = () => null,
    onInitialize,
    initializing = false,
    perCountryInitialization = false,
    initializationReportPolicy,
    eventActions,
    onView,
    onFollow,
    onReview,
    onPreview,
}) => {
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const {isGoldUser, reauthWithGold} = authContext
    const {globalSettings} = useContext(SettingsContext)

    const {canReadPublish, canPublishCreate} = usePublishPermissions(publishType)

    /**
     * Specific Handler for "Publish Changes" Button: Incorporates
     * re-authentication logic for actions that require Gold-level permissions.
     */
    const handlePublish = async () => {
        try {
            if (!isGoldUser()) {
                sessionStorage.setItem(
                    EPublishActions.PENDING_PUBLISH_ACTION,
                    window.location.pathname
                )
                await reauthWithGold(getPublishTabUrl())
            } else {
                onGenerate()
            }
        } catch (error) {
            console.error("Re-authentication failed:", error)
        }
    }

    const Empty = () => (
        <ResourceListStyles.EmptyBox>
            <Typography variant="h4" paragraph>
                {t("publish.empty.header")}
            </Typography>
            {/* The route generates only what the user may write: an
                election's own publisher, its election's (meta#15537). */}
            {canWrite && canPublishCreate && canReadPublish && (
                <>
                    <Button onClick={handlePublish} className="publish-add-button">
                        <Add aria-hidden="true" />
                        {t("publish.empty.action")}
                    </Button>
                    <Typography variant="body1" paragraph>
                        {t("common.resources.noResult.askCreate")}
                    </Typography>
                </>
            )}
        </ResourceListStyles.EmptyBox>
    )

    if (!canReadPublish) {
        // No publication toolbar to read, but the event's own controls stay.
        return publishType === EPublishType.Event && eventActions ? (
            <Box sx={{width: "100%"}}>
                <Box
                    className="publish-event-actions"
                    sx={{
                        display: "flex",
                        flexWrap: "wrap",
                        alignItems: "center",
                        justifyContent: "flex-end",
                        gap: 0.5,
                        mb: 1,
                    }}
                >
                    {eventActions}
                </Box>
                <Empty />
            </Box>
        ) : (
            <Empty />
        )
    }

    const publishActions = (
        type: EPublishActionsType.List | EPublishActionsType.Status
    ): ReactElement => (
        <PublishActions
            publishType={publishType}
            status={status}
            electionStatus={electionStatus}
            electionPresentation={electionPresentation}
            changingStatus={changingStatus}
            kioskModeEnabled={kioskModeEnabled}
            onlineModeEnabled={onlineModeEnabled}
            earlyVotingEnabled={earlyVotingEnabled}
            telephoneVotingEnabled={telephoneVotingEnabled}
            onGenerate={onGenerate}
            onChangeStatus={onChangeStatus}
            onInitialize={onInitialize}
            initializing={initializing}
            perCountryInitialization={perCountryInitialization}
            initializationReportPolicy={initializationReportPolicy}
            eventActions={eventActions}
            type={type}
        />
    )

    return (
        <Box>
            <List
                actions={publishActions(EPublishActionsType.List)}
                resource="sequent_backend_ballot_publication"
                queryOptions={{refetchInterval: globalSettings.QUERY_POLL_INTERVAL_MS}}
                filter={
                    electionId
                        ? {
                              election_event_id: electionEventId,
                              election_id: electionId,
                          }
                        : {
                              election_event_id: electionEventId,
                          }
                }
                sort={{field: "created_at", order: "DESC"}}
                filters={filters}
                sx={{
                    "flexGrow": 2,
                    "minWidth": 0,
                    // The history table's own width must not widen the panel or
                    // the toolbar: the table scrolls inside its card instead.
                    "& .RaList-main": {minWidth: 0},
                    "& .RaList-actions": {flexWrap: "wrap", minWidth: 0},
                    // With no filter shown, the empty filter form shares the
                    // buttons' line instead of taking a blank line above them.
                    "& .RaList-actions > form": {flex: "0 1 auto"},
                    "& .RaList-content": {overflowX: "auto", contain: "inline-size"},
                }}
                empty={
                    <EmptyWithStatus statusActions={publishActions(EPublishActionsType.Status)}>
                        <Empty />
                    </EmptyWithStatus>
                }
                disableSyncWithLocation
            >
                <ResetFilters />
                <HeaderTitle title={"publish.header.history"} subtitle="" />
                <PublishHistory
                    electionEventId={electionEventId}
                    publishType={publishType}
                    onView={onView}
                    onFollow={onFollow}
                    onReview={onReview}
                    onPreview={onPreview}
                />
            </List>
        </Box>
    )
}
