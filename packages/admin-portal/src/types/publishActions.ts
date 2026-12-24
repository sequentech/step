// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

export enum EPublishActions {
    PENDING_START_VOTING = "pendingStartVotingPeriod",
    PENDING_PAUSE_VOTING = "pendingPauseVotingPeriod",
    PENDING_STOP_VOTING = "pendingStopVotingPeriod",
    PENDING_PUBLISH_ACTION = "pendingPublishAction",
    PENDING_PUBLISH_REVIEW = "pendingPublishReview",
    PENDING_STOP_KIOSK_ACTION = "pendingStopKioskAction",
    PENDING_GENERATE_INITIALIZATION_REPORT = "pendingGenerateInitializationReport",
}
