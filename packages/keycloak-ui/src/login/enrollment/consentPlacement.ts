// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {MessageChannel, MessagingConsentScope, type KcContext} from "../KcContext"

type Register = Extract<KcContext, {pageId: "register.ftl"}>

const TERMS_OF_SERVICE = "termsOfService"

export type ConsentNotice = {
    text: string
    // The language tag the notice was approved under.
    lang: string
    consentLabel: string
}

const own = (object: object | undefined, key: string) =>
    object !== undefined && object !== null && Object.prototype.hasOwnProperty.call(object, key)

/** Whether the page carries terms of service in any form: as a context key or a profile field. */
export function hasTermsOfService(kcContext: Register): boolean {
    return (
        (kcContext as unknown as Record<string, unknown>).termsAcceptanceRequired === true ||
        own(kcContext, TERMS_OF_SERVICE) ||
        own(kcContext.profile?.attributesByName, TERMS_OF_SERVICE)
    )
}

/**
 * The approved notice to show next to the messaging consent before the submit button, or
 * undefined to leave the consent where it is. Every condition must hold, checked at run time
 * since the context is JSON: an explicit opt-in, declared transactional, approved for this
 * consent version, with a nonempty notice in the page's language, and no terms of service.
 */
export function approvedConsentNotice(
    kcContext: Register,
    languageTag: string
): ConsentNotice | undefined {
    if (hasTermsOfService(kcContext)) {
        return undefined
    }
    const optIn: unknown = kcContext.messagingConsentPlacement
    if (typeof optIn !== "object" || optIn === null) {
        return undefined
    }
    const {beforeSubmit, scope, consentVersion, notice, consentLabel} = optIn as Record<
        string,
        unknown
    >
    const version = kcContext.messagingConsentVersion
    if (
        beforeSubmit !== true ||
        scope !== MessagingConsentScope.Transactional ||
        typeof consentVersion !== "string" ||
        consentVersion.trim() === "" ||
        consentVersion !== version ||
        typeof notice !== "object" ||
        notice === null ||
        !own(notice, languageTag) ||
        typeof consentLabel !== "object" ||
        consentLabel === null ||
        !own(consentLabel, languageTag)
    ) {
        return undefined
    }
    const text = (notice as Record<string, unknown>)[languageTag]
    const label = (consentLabel as Record<string, unknown>)[languageTag]
    if (
        typeof text !== "string" ||
        text.trim() === "" ||
        typeof label !== "string" ||
        label.trim() === ""
    ) {
        return undefined
    }
    return {text, lang: languageTag, consentLabel: label}
}

/** The notice when the consent moves for this channel: only Email's ever does. */
export function consentNoticeFor(
    kcContext: Register,
    languageTag: string,
    channel: MessageChannel,
    effectiveConsentLabel: string
): ConsentNotice | undefined {
    if (channel !== MessageChannel.Email) {
        return undefined
    }
    const notice = approvedConsentNotice(kcContext, languageTag)
    // Placement is not new consent wording. The same recorded version must mean the same text.
    return notice?.consentLabel === effectiveConsentLabel ? notice : undefined
}
