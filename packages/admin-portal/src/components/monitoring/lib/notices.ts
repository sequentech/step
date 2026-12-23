// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {TFunction} from "i18next"
import {EMonitoringNotice} from "../types"

const CODE = /^[A-Z0-9]+(?:_[A-Z0-9]+)*$/

/** `SOMETHING_NEW` as "Something new"; text that is not a code as it is. */
export function humaniseCode(code: string): string {
    if (!CODE.test(code)) return code
    const words = code.toLowerCase().replace(/_/g, " ")
    return words.charAt(0).toUpperCase() + words.slice(1)
}

/** Why a producer is not connected, in the viewer's language; an unknown reason as words. */
export function reasonText(t: TFunction, reason: string): string {
    return t(`monitoring.reasons.${reason}`, {defaultValue: humaniseCode(reason)})
}

/** What the event's monitoring settings say that a notice's words can name. */
export interface MonitoringNoticeContext {
    /** Who delivers the attack detection feed. */
    detectionsOwner?: string | null
}

/** A notice the server sent, in the viewer's language; an unknown one as words. */
export function noticeText(
    t: TFunction,
    code: string,
    {detectionsOwner}: MonitoringNoticeContext = {}
): string {
    const owner = detectionsOwner?.trim()
    if (owner && code === EMonitoringNotice.DETECTIONS_BY_SIGN_IN_RULES) {
        return t(`monitoring.noticeOwners.${code}`, {owner})
    }
    return t(`monitoring.notices.${code}`, {defaultValue: humaniseCode(code)})
}
