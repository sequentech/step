// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Alert, AlertTitle, Box, Button, CircularProgress} from "@mui/material"
import {useTranslation} from "react-i18next"
import type {IDesignPublishResult, IDesignReview} from "@/queries/CheckBallotPublicationDesign"
import {designReviewState} from "./designReviewState"

export interface DesignReviewProps {
    /** The last review, or null before one was asked for. */
    review: IDesignReview | null
    loading: boolean
    failed: boolean
    onCheck: () => void
    /** Offered for an approved design when the user may publish; never for voting. */
    onDesignPublish?: () => void
    designPublishing?: boolean
    designPublishResult?: IDesignPublishResult | null
    designPublishFailed?: string | null
}

/**
 * Review of a generated publication against the event's signed configuration,
 * before keys or before publishing. Checking changes nothing: the draft is
 * not published, and it is never for voting until the normal Publish, which
 * still requires verified election keys.
 */
export const DesignReview: React.FC<DesignReviewProps> = ({
    review,
    loading,
    failed,
    onCheck,
    onDesignPublish,
    designPublishing = false,
    designPublishResult = null,
    designPublishFailed = null,
}) => {
    const {t} = useTranslation()
    const state = review ? designReviewState(review) : null
    return (
        <Box sx={{display: "flex", flexDirection: "column", gap: 1}}>
            <Box sx={{display: "flex", alignItems: "center", gap: 1}}>
                <Button
                    variant="outlined"
                    onClick={onCheck}
                    disabled={loading}
                    className="publish-design-review-button"
                >
                    {t("publish.designReview.check")}
                </Button>
                {loading && (
                    <CircularProgress size={20} aria-label={t("publish.designReview.checking")} />
                )}
            </Box>
            {failed && <Alert severity="error">{t("publish.designReview.failed")}</Alert>}
            {state && (
                <>
                    {state.design === "approved" && (
                        <Alert severity="success">
                            <AlertTitle>{t("publish.designReview.approvedTitle")}</AlertTitle>
                            {t("publish.designReview.approved", {
                                revision: review?.signed?.revision,
                            })}
                        </Alert>
                    )}
                    {state.design === "approved" && onDesignPublish && !designPublishResult && (
                        <Box>
                            <Button
                                variant="contained"
                                onClick={onDesignPublish}
                                disabled={designPublishing}
                                className="publish-design-publish-button"
                            >
                                {t("publish.designReview.designPublish")}
                            </Button>
                        </Box>
                    )}
                    {designPublishResult?.design_published && (
                        <Alert severity="info">
                            <AlertTitle>
                                {t("publish.designReview.designPublishedTitle")}
                            </AlertTitle>
                            {t("publish.designReview.designPublished")}
                        </Alert>
                    )}
                    {designPublishResult?.signing_request &&
                        !designPublishResult.design_published && (
                            <Alert severity="info">
                                {t("publish.designReview.designPublishWaiting", {
                                    code: designPublishResult.signing_request.code,
                                    count: designPublishResult.signing_request.required,
                                })}
                            </Alert>
                        )}
                    {designPublishFailed && <Alert severity="error">{designPublishFailed}</Alert>}
                    {state.design === "not-approved" && (
                        <Alert severity="error">
                            <AlertTitle>{t("publish.designReview.notApprovedTitle")}</AlertTitle>
                            {t("publish.designReview.notApproved")}
                            <ul>
                                {state.mismatches.map((mismatch) => (
                                    <li key={mismatch}>{mismatch}</li>
                                ))}
                            </ul>
                        </Alert>
                    )}
                    {state.design === "unsigned" && (
                        <Alert severity="info">{t("publish.designReview.unsigned")}</Alert>
                    )}
                    {state.notForVoting && (
                        <Alert severity="warning" role="status">
                            <AlertTitle>{t("publish.designReview.notForVotingTitle")}</AlertTitle>
                            {state.keysPending
                                ? t("publish.designReview.keysPending")
                                : t("publish.designReview.notPublished")}
                        </Alert>
                    )}
                </>
            )}
        </Box>
    )
}
