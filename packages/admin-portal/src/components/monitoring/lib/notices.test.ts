// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import i18next from "i18next"
import {EMonitoringNotice} from "../types"
import {humaniseCode, noticeText, reasonText} from "./notices"
import en from "../../../translations/en"

const LANGUAGES = ["cat", "en", "es", "eu", "fr", "gl", "nl", "tl"]

describe("humaniseCode", () => {
    it("reads a code as words", () => {
        expect(humaniseCode("SOMETHING_NEW_HAPPENED")).toBe("Something new happened")
        expect(humaniseCode("X")).toBe("X")
    })

    it("leaves text that is not a code as it is", () => {
        expect(humaniseCode("Already a sentence.")).toBe("Already a sentence.")
    })
})

describe("noticeText", () => {
    let t: typeof i18next.t
    beforeAll(async () => {
        const instance = i18next.createInstance()
        await instance.init({
            lng: "en",
            resources: {en: {translation: en.translations}},
            interpolation: {escapeValue: false},
        })
        t = instance.t
    })

    it("words every notice the server sends, not its code", () => {
        for (const code of Object.values(EMonitoringNotice)) {
            const text = noticeText(t, code)
            expect(text).not.toBe(code)
            expect(text).toBe(en.translations.monitoring.notices[code])
        }
        expect(noticeText(t, EMonitoringNotice.UNREGISTERED_ATTEMPTS_AT_EVENT_SCOPE_ONLY)).toMatch(
            /whole event/
        )
    })

    it("reads a notice this build does not know as words", () => {
        expect(noticeText(t, "SOMETHING_NEW")).toBe("Something new")
    })

    it("names who delivers the detection feed when the settings say", () => {
        expect(
            noticeText(t, EMonitoringNotice.DETECTIONS_BY_SIGN_IN_RULES, {
                detectionsOwner: " Story SOC ",
            })
        ).toBe(
            "Interim figures: detections are counted from sign-in events by Step's own rules until Story SOC's attack detection feed is connected."
        )
    })

    it("keeps the words without an owner when the settings name none", () => {
        const plain = en.translations.monitoring.notices.DETECTIONS_BY_SIGN_IN_RULES
        expect(noticeText(t, EMonitoringNotice.DETECTIONS_BY_SIGN_IN_RULES)).toBe(plain)
        for (const detectionsOwner of [null, "", "   "]) {
            expect(
                noticeText(t, EMonitoringNotice.DETECTIONS_BY_SIGN_IN_RULES, {detectionsOwner})
            ).toBe(plain)
        }
        expect(plain).toMatch(/until an attack detection feed is connected/)
    })

    it("names the owner only in the detections notice", () => {
        expect(
            noticeText(t, EMonitoringNotice.ISSUES_RECORDED_IN_STEP, {detectionsOwner: "Story SOC"})
        ).toBe("Interim figures: issues recorded in Step until a helpdesk system is connected.")
        expect(noticeText(t, "SOMETHING_NEW", {detectionsOwner: "Story SOC"})).toBe("Something new")
    })

    it("words a reason a producer is not connected for, and an unknown one as words", () => {
        expect(reasonText(t, "HELPDESK_INTEGRATION")).toBe("no helpdesk system is connected")
        expect(reasonText(t, "STORY_FEED")).toBe("Story feed")
        expect(reasonText(t, "Not delivered yet.")).toBe("Not delivered yet.")
    })

    it.each(LANGUAGES)("has every notice in %s", (lang) => {
        // eslint-disable-next-line @typescript-eslint/no-require-imports
        const translations = require(`../../../translations/${lang}`).default
        for (const code of Object.values(EMonitoringNotice)) {
            expect(translations.translations.monitoring.notices[code]).toEqual(expect.any(String))
        }
        expect(
            translations.translations.monitoring.noticeOwners[
                EMonitoringNotice.DETECTIONS_BY_SIGN_IN_RULES
            ]
        ).toContain("{{owner}}")
    })
})
