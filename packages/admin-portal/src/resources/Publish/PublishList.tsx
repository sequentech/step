// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {ReactElement, useState, useContext, useEffect, useCallback} from "react"
import {useTranslation} from "react-i18next"
import {Visibility, Preview, Publish} from "@mui/icons-material"
import {IconButton, Dialog} from "@sequentech/ui-essentials"
import {Box, Typography, Button, DialogContent, DialogActions} from "@mui/material"
import {faPlus} from "@fortawesome/free-solid-svg-icons"
import {EPublishActions} from "@/types/publishActions"

import {
    List,
    TextField,
    DateField,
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
import {Sequent_Backend_Ballot_Publication, VotingStatusChannel} from "@/gql/graphql"
import {IElectionPresentation, IElectionStatus, IChannelButtonInfo} from "@sequentech/ui-core"
import {usePublishPermissions} from "./usePublishPermissions"
import {ThreeStateDatagridHeader} from "@/components/ThreeStateDatagridHeader"
import {EPublicationStatus, hasBallots} from "@/services/publicationStatus"
import {DATE_TIME_FORMAT} from "@/services/dateTimeFormat"
import {PublicationStatusCell} from "./PublicationStatusCell"
import {getPublishTabUrl} from "./publishReauth"
import {usePublicationTasks} from "./usePublicationTasks"

const OMIT_FIELDS: string[] = []

const filters: Array<ReactElement> = [
    <TextInput source="id" key={0} />,
    <BooleanInput source="is_generated" key={1} />,
]

interface PublishHistoryProps {
    electionEventId: number | string | undefined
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
    onView,
    onFollow,
    onReview,
    onPreview,
}) => {
    const {t, i18n} = useTranslation()
    const {canWritePublish, canPublishChanges, showPublishPreview, showPublishView} =
        usePublishPermissions()
    const canPublish = canWritePublish && canPublishChanges
    const {data, refetch} = useListContext<Sequent_Backend_Ballot_Publication>()
    const {getTask, getStatus} = usePublicationTasks(electionEventId, data, refetch)

    const isGenerating = (publication: unknown) =>
        getStatus(publication as Sequent_Backend_Ballot_Publication) ===
        EPublicationStatus.GENERATING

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
            showAction: (_id, publication) =>
                showPublishPreview && hasBallots(publication as Sequent_Backend_Ballot_Publication),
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
            <DateField
                source="published_at"
                showTime
                locales={i18n.language}
                options={DATE_TIME_FORMAT}
            />
            <DateField
                source="created_at"
                showTime
                locales={i18n.language}
                options={DATE_TIME_FORMAT}
            />
            <WrapperField label={String(t("common.label.actions"))}>
                <ActionsColumn actions={actions} />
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
} & Omit<PublishHistoryProps, "electionEventId">

export const PublishList: React.FC<TPublishList> = ({
    status,
    publishType,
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
    onView,
    onFollow,
    onReview,
    onPreview,
}) => {
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const {isGoldUser, reauthWithGold} = authContext

    const {canReadPublish, canPublishCreate} = usePublishPermissions()

    /**
     * Specific Handler for "Publish Changes" Button: Incorporates
     * re-authentication logic for actions that require Gold-level permissions.
     */
    const handlePublish = async () => {
        try {
            if (!isGoldUser()) {
                sessionStorage.setItem(EPublishActions.PENDING_PUBLISH_ACTION, "true")
                await reauthWithGold(getPublishTabUrl(publishType))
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
            {canPublishCreate && canReadPublish && (
                <>
                    <Button onClick={handlePublish} className="publish-add-button">
                        <IconButton icon={faPlus as any} fontSize="24px" />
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
        return <Empty />
    }

    return (
        <Box>
            <List
                actions={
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
                        type={EPublishActionsType.List}
                    />
                }
                resource="sequent_backend_ballot_publication"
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
                sx={{flexGrow: 2}}
                empty={<Empty />}
                disableSyncWithLocation
            >
                <ResetFilters />
                <HeaderTitle title={"publish.header.history"} subtitle="" />
                <PublishHistory
                    electionEventId={electionEventId}
                    onView={onView}
                    onFollow={onFollow}
                    onReview={onReview}
                    onPreview={onPreview}
                />
            </List>
        </Box>
    )
}
