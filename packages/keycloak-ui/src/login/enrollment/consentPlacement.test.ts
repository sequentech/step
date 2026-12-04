// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {MessageChannel, MessagingConsentScope, type KcContext} from "../KcContext"
import {approvedConsentNotice, consentNoticeFor, hasTermsOfService} from "./consentPlacement"

type Register = Extract<KcContext, {pageId: "register.ftl"}>

// Synthetic text only: no real notice or legal wording.
const OPT_IN = {
    beforeSubmit: true,
    scope: MessagingConsentScope.Transactional,
    consentVersion: "1",
    notice: {en: "Synthetic notice.", tl: "Synthetic TL notice."},
    consentLabel: {en: "Receive synthetic codes.", tl: "Synthetic TL label."},
}

function page(extra: Record<string, unknown> = {}): Register {
    return {
        pageId: "register.ftl",
        profile: {attributesByName: {email: {name: "email"}}},
        messagingConsentVersion: "1",
        messagingConsentPlacement: OPT_IN,
        ...extra,
    } as unknown as Register
}

describe("approvedConsentNotice", () => {
    it("gives the notice in the page's language when every condition holds", () => {
        expect(approvedConsentNotice(page(), "en")).toEqual({
            text: "Synthetic notice.",
            lang: "en",
            consentLabel: "Receive synthetic codes.",
        })
        expect(approvedConsentNotice(page(), "tl")).toEqual({
            text: "Synthetic TL notice.",
            lang: "tl",
            consentLabel: "Synthetic TL label.",
        })
    })

    it("keeps the consent in place without an opt-in", () => {
        expect(approvedConsentNotice(page({messagingConsentPlacement: undefined}), "en")).toBe(
            undefined
        )
        expect(approvedConsentNotice(page({messagingConsentPlacement: null}), "en")).toBe(undefined)
        expect(approvedConsentNotice(page({messagingConsentPlacement: "true"}), "en")).toBe(
            undefined
        )
    })

    it.each([
        ["beforeSubmit false", {beforeSubmit: false}],
        ["beforeSubmit as a string", {beforeSubmit: "true"}],
        ["another scope", {scope: "MARKETING"}],
        ["no scope", {scope: undefined}],
        ["another consent version", {consentVersion: "2"}],
        ["an empty consent version", {consentVersion: ""}],
        ["no checkbox wording", {consentLabel: undefined}],
        ["blank checkbox wording", {consentLabel: {en: " "}}],
        ["no notice", {notice: undefined}],
        ["an empty notice", {notice: {en: ""}}],
        ["a blank notice", {notice: {en: "   "}}],
        ["a notice that isn't text", {notice: {en: 1}}],
    ])("keeps the consent in place with %s", (_, change) => {
        const context = page({messagingConsentPlacement: {...OPT_IN, ...change}})
        expect(approvedConsentNotice(context, "en")).toBe(undefined)
    })

    it("needs the page's consent version to match, not just the opt-in's", () => {
        const context = page({messagingConsentVersion: undefined})
        expect(approvedConsentNotice(context, "en")).toBe(undefined)
    })

    it("invents no notice for a language the opt-in lacks", () => {
        expect(approvedConsentNotice(page(), "es")).toBe(undefined)
    })

    it("never moves the consent while terms of service are present in any form", () => {
        for (const value of [true, false, undefined, null, {}]) {
            expect(approvedConsentNotice(page({termsOfService: value}), "en")).toBe(undefined)
        }
        expect(approvedConsentNotice(page({termsAcceptanceRequired: true}), "en")).toBe(undefined)
        const withAttribute = page({
            profile: {attributesByName: {termsOfService: {name: "termsOfService"}}},
        })
        expect(hasTermsOfService(withAttribute)).toBe(true)
        expect(approvedConsentNotice(withAttribute, "en")).toBe(undefined)
        expect(hasTermsOfService(page())).toBe(false)
    })
})

describe("consentNoticeFor", () => {
    it("refuses alternate wording under the same recorded consent version", () => {
        expect(
            consentNoticeFor(page(), "en", MessageChannel.Email, "Different deployed label.")
        ).toBe(undefined)
    })
    it("moves only Email's consent", () => {
        expect(
            consentNoticeFor(page(), "en", MessageChannel.Email, OPT_IN.consentLabel.en)
        ).toEqual({
            text: "Synthetic notice.",
            lang: "en",
            consentLabel: "Receive synthetic codes.",
        })
        for (const channel of [
            MessageChannel.Sms,
            MessageChannel.WhatsApp,
            MessageChannel.Viber,
            MessageChannel.Messenger,
        ]) {
            expect(consentNoticeFor(page(), "en", channel, OPT_IN.consentLabel.en)).toBe(undefined)
        }
    })
})
