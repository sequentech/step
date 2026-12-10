// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {TFunction} from "i18next"
import {
    EHelpdeskIssueFilter,
    EHelpdeskIssueStatus,
    HELPDESK_CATEGORY_MAX_LENGTH,
    type MonitoringHelpdeskIssueInput,
    type MonitoringListHelpdeskIssuesVariables,
    type MonitoringPostOption,
} from "../types"
import {
    EMonitoringErrorCode,
    monitoringErrorCode,
    monitoringErrorMessage,
    monitoringProblems,
} from "./errors"

/** The statuses an issue can be moved to from the list. */
export const HELPDESK_NEXT_STATUSES: Record<EHelpdeskIssueStatus, EHelpdeskIssueStatus[]> = {
    [EHelpdeskIssueStatus.OPEN]: [EHelpdeskIssueStatus.IN_PROGRESS, EHelpdeskIssueStatus.RESOLVED],
    [EHelpdeskIssueStatus.IN_PROGRESS]: [EHelpdeskIssueStatus.RESOLVED],
    [EHelpdeskIssueStatus.RESOLVED]: [EHelpdeskIssueStatus.OPEN],
}

/** Where an issue in a status this build does not know can be moved: nowhere. */
export function helpdeskNextStatuses(status: string): EHelpdeskIssueStatus[] {
    return Object.prototype.hasOwnProperty.call(HELPDESK_NEXT_STATUSES, status)
        ? HELPDESK_NEXT_STATUSES[status as EHelpdeskIssueStatus]
        : []
}

/** list-issues' `status` for a filter; every issue without one. */
export function helpdeskStatusFilter(
    filter: EHelpdeskIssueFilter
): MonitoringListHelpdeskIssuesVariables["status"] {
    switch (filter) {
        case EHelpdeskIssueFilter.ALL:
            return null
        case EHelpdeskIssueFilter.PENDING:
            return EHelpdeskIssueFilter.PENDING
        case EHelpdeskIssueFilter.RESOLVED:
            return EHelpdeskIssueStatus.RESOLVED
    }
}

/** The Log issue form, as typed. */
export interface HelpdeskIssueForm {
    /** Empty for no Post. */
    postId: string
    /** Empty for no region. */
    region: string
    category: string
    reference: string
    status: EHelpdeskIssueStatus
}

/** A new issue: the pinned Post and its region when the dashboard has one, open. */
export function emptyHelpdeskIssueForm(
    posts: MonitoringPostOption[],
    pinnedPost?: string | null
): HelpdeskIssueForm {
    const pinned = pinnedPost ? posts.find((post) => post.key === pinnedPost) : undefined
    return {
        postId: pinnedPost ?? "",
        region: pinned?.region ?? "",
        category: "",
        reference: "",
        status: EHelpdeskIssueStatus.OPEN,
    }
}

/** A category is required, and at most 100 characters once trimmed. */
export function isHelpdeskCategoryValid(category: string): boolean {
    const trimmed = category.trim()
    return trimmed.length > 0 && trimmed.length <= HELPDESK_CATEGORY_MAX_LENGTH
}

/** The issue record-issues is sent: what was left empty is left out. */
export function helpdeskIssueInput(form: HelpdeskIssueForm): MonitoringHelpdeskIssueInput {
    const reference = form.reference.trim()
    return {
        category: form.category.trim(),
        status: form.status,
        ...(form.postId ? {post_id: form.postId} : {}),
        ...(form.region ? {region: form.region} : {}),
        ...(reference ? {external_id: reference} : {}),
    }
}

/** Why Harvest refused a helpdesk change, in the viewer's language. */
export function helpdeskFailure(error: unknown, t: TFunction): string {
    if (monitoringErrorCode(error) === EMonitoringErrorCode.INVALID) {
        const reasons = monitoringProblems(error)
            .map(({message}) => message)
            .filter(Boolean)
        return [t("monitoring.helpdesk.invalid"), ...reasons].join(" ")
    }
    return t(monitoringErrorMessage(error))
}
