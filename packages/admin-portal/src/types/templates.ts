// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {EChannelSelection, IInstantMessageConfig} from "./messaging"

export enum EIntegrityCheckError {
    IO_ERROR = "io-error",
    HASH_MISSMATCH = "hash-mismatch",
    HASH_COMPUTING_ERROR = "hash-computing-error",
}

export enum IAudienceSelection {
    ALL_USERS = "ALL_USERS",
    NOT_VOTED = "NOT_VOTED",
    VOTED = "VOTED",
    SELECTED = "SELECTED",
}

export enum ETemplateType {
    CREDENTIALS = "CREDENTIALS",
    INITIALIZATION_REPORT = "INITIALIZATION_REPORT",
    ELECTORAL_RESULTS = "ELECTORAL_RESULTS",
    BALLOT_IMAGES = "BALLOT_IMAGES",
    VVPAT = "VVPAT",
    BALLOT_RECEIPT = "BALLOT_RECEIPT",
    ACTIVITY_LOGS = "ACTIVITY_LOGS",
    MANUAL_VERIFICATION = "MANUAL_VERIFICATION",
    PARTICIPATION_REPORT = "PARTICIPATION_REPORT",
    OV_WHO_VOTED = "OV_WHO_VOTED",
    ENROLLMENT_STATUS = "ENROLLMENT_STATUS",
    CONFIGURATION_REPORT = "CONFIGURATION_REPORT",
    TRANSMISSION_REPORT = "TRANSMISSION_REPORT",
}

export enum ITemplateMethod {
    EMAIL = "EMAIL",
    SMS = "SMS",
    DOCUMENT = "DOCUMENT",
    WHATSAPP = "WHATSAPP",
    VIBER = "VIBER",
    MESSENGER = "MESSENGER",
}

/** Methods that send a message to the voter, in the order they are offered. */
export const MESSAGE_TEMPLATE_METHODS: ITemplateMethod[] = [
    ITemplateMethod.WHATSAPP,
    ITemplateMethod.VIBER,
    ITemplateMethod.MESSENGER,
    ITemplateMethod.SMS,
    ITemplateMethod.EMAIL,
]

export interface IEmail {
    subject: string
    plaintext_body: string
    html_body: string
}

export interface ISmsConfig {
    message: string
}

export type IMethods = Partial<Record<ITemplateMethod, boolean>>

export interface ISendTemplateBody {
    audience_selection?: IAudienceSelection
    audience_voter_ids?: Array<string>
    communication_method?: ITemplateMethod
    schedule_now?: boolean
    schedule_date?: string
    name?: string
    alias?: string
    document?: string
    email?: IEmail
    sms?: ISmsConfig
    whatsapp?: IInstantMessageConfig
    viber?: IInstantMessageConfig
    messenger?: IInstantMessageConfig
    /** Parse-only: written by the first release, ignored now. */
    channel_selection?: EChannelSelection
    pdf_options?: IPdfOptions
    selected_methods?: IMethods
    secret_attribute_names?: string[]
}

export interface ICommTemplates {
    email_config?: IEmail
    sms_config?: ISmsConfig
}

/** The kinds of account the Activity Logs can be filtered by. */
export enum ELogAccountKind {
    SBEI = "SBEI",
    OFOV = "OFOV",
    VOTER = "VOTER",
}

/** The entries an Activity Logs report prints. */
export enum EActivityLogView {
    /** Every entry its other options keep. */
    ALL_ENTRIES = "ALL_ENTRIES",
    /** Each tally and closure of voting with the SBEI signatures that authorized it. */
    TALLY_AUTHORIZATION = "TALLY_AUTHORIZATION",
}

export interface IReportOptions {
    max_items_per_report: number
    max_threads: number
    /**
     * Transmission Report: keep only this country's page of each Post.
     * Activity Logs: keep only the entries of this country's areas.
     * Vote receipts, ballot images, VVPAT, list of OVs who voted and
     * Statistical Report: keep only this country's areas in each Post.
     */
    country?: string
    /** Activity Logs: keep only the entries of this kind of account. */
    account_kind?: ELogAccountKind
    /** Activity Logs: the entries it prints; every entry when unset. */
    log_view?: EActivityLogView
    /** Statistical Report: add each Post's per-country turnout. */
    by_country?: boolean
    /** Results report title, e.g. "Election Return". */
    report_title?: string
}

export interface IExtraConfig {
    pdf_options?: JSON
    report_options?: IReportOptions
    communication_templates?: ICommTemplates
}

export interface IRECEIPTS {
    [key: string]: {
        allowed?: boolean
        template?: string | null
    }
}

export interface IPdfOptions {
    landscape?: boolean
    displayHeaderFooter?: boolean
    printBackground?: boolean
    scale?: number
    paperWidth?: number
    paperHeight?: number
    marginTop?: number
    marginBottom?: number
    marginLeft?: number
    marginRight?: number
    pageRanges?: string
    ignoreInvalidPageRanges?: boolean
    headerTemplate?: string
    footerTemplate?: string
    preferCssPageSize?: boolean
    transferMode?: string
}
