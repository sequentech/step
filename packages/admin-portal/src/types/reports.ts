// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETemplateType} from "./templates"

export enum ReportActions {
    EDIT = "edit",
    DELETE = "delete",
    GENERATE = "generate",
    PREVIEW = "preview",
    GENERATE_SCHEDULED = "generate-scheduled",
}

export enum EReportType {
    INITIALIZATION_REPORT = ETemplateType.INITIALIZATION_REPORT,
    ELECTORAL_RESULTS = ETemplateType.ELECTORAL_RESULTS,
    BALLOT_IMAGES = ETemplateType.BALLOT_IMAGES,
    BALLOT_RECEIPT = ETemplateType.BALLOT_RECEIPT,
    ACTIVITY_LOGS = ETemplateType.ACTIVITY_LOGS,
    MANUAL_VERIFICATION = ETemplateType.MANUAL_VERIFICATION,
    PARTICIPATION_REPORT = ETemplateType.PARTICIPATION_REPORT,
    CREDENTIALS = ETemplateType.CREDENTIALS,
    OV_WHO_VOTED = ETemplateType.OV_WHO_VOTED,
    ENROLLMENT_STATUS = ETemplateType.ENROLLMENT_STATUS,
    CONFIGURATION_REPORT = ETemplateType.CONFIGURATION_REPORT,
    TRANSMISSION_REPORT = ETemplateType.TRANSMISSION_REPORT,
}

export enum EReportElectionPolicy {
    ELECTION_REQUIRED = "ELECTION_REQUIRED",
    ELECTION_ALLOWED = "ELECTION_ALLOWED",
    ELECTION_NOT_ALLOWED = "ELECTION_NOT_ALLOWED",
}

export const reportTypeConfig: {
    [key: string]: {
        actions: ReportActions[]
        templateRequired?: boolean
        electionPolicy?: EReportElectionPolicy
        associatedTemplateType?: ETemplateType
    }
} = {
    [EReportType.INITIALIZATION_REPORT]: {
        actions: [ReportActions.EDIT, ReportActions.DELETE, ReportActions.PREVIEW],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_REQUIRED,
        associatedTemplateType: ETemplateType.INITIALIZATION_REPORT,
    },
    [EReportType.ELECTORAL_RESULTS]: {
        actions: [ReportActions.EDIT, ReportActions.DELETE, ReportActions.PREVIEW],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_REQUIRED,
        associatedTemplateType: ETemplateType.ELECTORAL_RESULTS,
    },
    // Generated from the tally: a Post's row, else the event-wide one,
    // which All Posts uses.
    [EReportType.BALLOT_IMAGES]: {
        actions: [ReportActions.EDIT, ReportActions.DELETE, ReportActions.PREVIEW],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.BALLOT_IMAGES,
    },
    // Generated after the tally for the Post it names, or every Post: the
    // receipts of every counted ballot, in one PDF. The template's
    // report_options.country keeps one country. Never scheduled.
    [EReportType.BALLOT_RECEIPT]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.BALLOT_RECEIPT,
    },
    [EReportType.ACTIVITY_LOGS]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
            ReportActions.GENERATE_SCHEDULED,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.ACTIVITY_LOGS,
    },
    [EReportType.MANUAL_VERIFICATION]: {
        actions: [ReportActions.EDIT, ReportActions.DELETE, ReportActions.PREVIEW],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_NOT_ALLOWED,
        associatedTemplateType: ETemplateType.MANUAL_VERIFICATION,
    },
    [EReportType.PARTICIPATION_REPORT]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
            ReportActions.GENERATE_SCHEDULED,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.PARTICIPATION_REPORT,
    },
    [EReportType.CREDENTIALS]: {
        actions: [ReportActions.EDIT, ReportActions.DELETE, ReportActions.PREVIEW],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_NOT_ALLOWED,
        associatedTemplateType: ETemplateType.CREDENTIALS,
    },
    // The list of voters who voted: for all Posts, or the one Post it names.
    // Never scheduled: a list of named voters is not mailed.
    [EReportType.OV_WHO_VOTED]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.OV_WHO_VOTED,
    },
    // The enrollment status list: every application of the Post it names,
    // or of every Post. Never scheduled: a list of named voters is not mailed.
    [EReportType.ENROLLMENT_STATUS]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.ENROLLMENT_STATUS,
    },
    // The print of the EMS-OV configuration the event was imported from.
    // The Transmission Report: one Post, or every Post when the report names
    // none. The template's report_options.country keeps one country.
    [EReportType.TRANSMISSION_REPORT]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_ALLOWED,
        associatedTemplateType: ETemplateType.TRANSMISSION_REPORT,
    },
    [EReportType.CONFIGURATION_REPORT]: {
        actions: [
            ReportActions.EDIT,
            ReportActions.DELETE,
            ReportActions.PREVIEW,
            ReportActions.GENERATE,
        ],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_NOT_ALLOWED,
        associatedTemplateType: ETemplateType.CONFIGURATION_REPORT,
    },
    default: {
        actions: [ReportActions.EDIT, ReportActions.DELETE, ReportActions.PREVIEW],
        templateRequired: false,
        electionPolicy: EReportElectionPolicy.ELECTION_REQUIRED,
    },
}

export enum EGenerateReportMode {
    REAL = "REAL",
    PREVIEW = "PREVIEW",
}
