// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useState} from "react"
import {useMutation} from "@apollo/client"
import {styled} from "@mui/material/styles"
import {Box, CircularProgress} from "@mui/material"
import {Button, Identifier, useNotify} from "react-admin"
import {useTranslation} from "react-i18next"
import {ArrowBackIosNew, Publish} from "@mui/icons-material"
import {Preview} from "@mui/icons-material"

import {DiffView} from "@/components/DiffView"
import {PublishActions} from "./PublishActions"
import {EPublishActionsType, EPublishType} from "./EPublishType"
import {PublishStatus} from "./EPublishStatus"
import {usePublishPermissions} from "./usePublishPermissions"
import PublishExport from "./PublishExport"
import {DesignReview} from "./DesignReview"
import {
    ESkippedElectionsVariant,
    type ISkippedElection,
    SkippedElectionsAlert,
} from "./SkippedElectionsAlert"
import {designPublishOffered} from "@/lib/signing/operationalApprovalPolicy"
import {
    CHECK_BALLOT_PUBLICATION_DESIGN,
    DESIGN_PUBLISH_BALLOT,
    type IDesignPublishResult,
    type IDesignReview,
} from "@/queries/CheckBallotPublicationDesign"
import {IChannelButtonInfo} from "@sequentech/ui-core"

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
    `,
    AccordionHeaderTitle: styled("span")`
        font-family: Roboto;
        font-size: 24px;
        font-weight: 700;
        line-height: 32px;
        letter-spacing: 0px;
        text-align: left;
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
    /** The elections this event publication leaves out, with why. */
    skippedElections?: ISkippedElection[]
}

export const PublishGenerate: React.FC<TPublishGenerate> = ({
    ballotPublicationId,
    publishType,
    data,
    status,
    changingStatus,
    readOnly,
    onBack = () => null,
    onPublish = () => null,
    onGenerate = () => null,
    fetchAllPublishChanges,
    onPreview = () => null,
    electionEventId,
    kioskModeEnabled,
    onlineModeEnabled,
    earlyVotingEnabled,
    telephoneVotingEnabled,
    skippedElections = [],
}): React.JSX.Element => {
    const {t} = useTranslation()
    const notify = useNotify()
    const [skippedDismissedFor, setSkippedDismissedFor] = useState<string | Identifier | null>(null)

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
    } = usePublishPermissions(publishType)

    // Read only: reviewing the draft's design publishes nothing.
    const [checkDesign] = useMutation<{check_ballot_publication_design: IDesignReview | null}>(
        CHECK_BALLOT_PUBLICATION_DESIGN
    )
    const [designReview, setDesignReview] = useState<IDesignReview | null>(null)
    const [designChecking, setDesignChecking] = useState(false)
    const [designFailed, setDesignFailed] = useState(false)
    // Design Publish: records the signed design, never for voting.
    const [designPublishBallot] = useMutation<{
        design_publish_ballot: IDesignPublishResult | null
    }>(DESIGN_PUBLISH_BALLOT)
    const [designPublishing, setDesignPublishing] = useState(false)
    const [designPublishResult, setDesignPublishResult] = useState<IDesignPublishResult | null>(
        null
    )
    const [designPublishFailed, setDesignPublishFailed] = useState<string | null>(null)
    const onDesignPublish = async () => {
        if (!ballotPublicationId) return
        setDesignPublishing(true)
        setDesignPublishFailed(null)
        try {
            const {data: result} = await designPublishBallot({
                variables: {
                    ballotPublicationId: String(ballotPublicationId),
                    electionEventId,
                },
            })
            const published = result?.design_publish_ballot
            if (!published) throw new Error(t("publish.designReview.designPublishFailed"))
            setDesignPublishResult(published)
        } catch (error) {
            setDesignPublishFailed(
                error instanceof Error && error.message
                    ? error.message
                    : t("publish.designReview.designPublishFailed")
            )
        } finally {
            setDesignPublishing(false)
        }
    }
    const reviewedDesign =
        designReview && designReview.ballot_publication_id === String(ballotPublicationId)
            ? designReview
            : null
    const onCheckDesign = async () => {
        if (!ballotPublicationId) return
        setDesignChecking(true)
        setDesignFailed(false)
        setDesignPublishResult(null)
        setDesignPublishFailed(null)
        try {
            const {data: result} = await checkDesign({
                variables: {
                    ballotPublicationId: String(ballotPublicationId),
                    electionEventId,
                },
            })
            const review = result?.check_ballot_publication_design
            if (!review) throw new Error("no design review")
            setDesignReview(review)
        } catch {
            setDesignReview(null)
            setDesignFailed(true)
        } finally {
            setDesignChecking(false)
        }
    }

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
            {ballotPublicationId && skippedDismissedFor !== ballotPublicationId ? (
                <SkippedElectionsAlert
                    variant={ESkippedElectionsVariant.PUBLICATION}
                    skipped={skippedElections}
                    onClose={() => setSkippedDismissedFor(ballotPublicationId)}
                />
            ) : null}
            {!readOnly && (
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
            )}

            <PublishGenerateStyled.Container>
                <PublishGenerateStyled.TitleWrapper>
                    <PublishGenerateStyled.AccordionHeaderTitle>
                        {readOnly ? t("publish.header.viewChange") : t("publish.header.change")}
                    </PublishGenerateStyled.AccordionHeaderTitle>
                    {readOnly && <PublishExport ballotPublicationId={ballotPublicationId} />}
                </PublishGenerateStyled.TitleWrapper>

                {!readOnly && canReadPublish && ballotPublicationId && data && (
                    <DesignReview
                        review={reviewedDesign}
                        loading={designChecking}
                        failed={designFailed}
                        onCheck={() => void onCheckDesign()}
                        onDesignPublish={
                            designPublishOffered(canWritePublish)
                                ? () => void onDesignPublish()
                                : undefined
                        }
                        designPublishing={designPublishing}
                        designPublishResult={designPublishResult}
                        designPublishFailed={designPublishFailed}
                    />
                )}

                {(data || status === PublishStatus.GeneratedLoading) && (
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
        </Box>
    )
}
