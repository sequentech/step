// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {enrollmentStartUrl, isIPad, showsCenterStageTip} from "./device"
import {CaptureStage} from "./types"

const IPAD_UA =
    "Mozilla/5.0 (iPad; CPU OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1"
const MAC_UA =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15"
const ANDROID_UA =
    "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"

describe("isIPad", () => {
    it("knows an iPad by its user agent", () => {
        expect(isIPad({userAgent: IPAD_UA, platform: "iPad", maxTouchPoints: 5})).toBe(true)
    })
    it("knows iPadOS Safari's desktop user agent by its touch points", () => {
        expect(isIPad({userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 5})).toBe(true)
    })
    it("leaves a Mac alone", () => {
        expect(isIPad({userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 0})).toBe(false)
    })
    it("leaves an Android tablet alone", () => {
        expect(isIPad({userAgent: ANDROID_UA, platform: "Linux armv8l", maxTouchPoints: 5})).toBe(
            false
        )
    })
})

describe("enrollmentStartUrl", () => {
    const base = "https://portal.example.com/tenant/t-1/event/e-2/login"

    it("is the portal's enrollment link, as the invitation sends it", () => {
        expect(enrollmentStartUrl({clientBaseUrl: base}, "https://kc.example.com/x")).toBe(
            "https://portal.example.com/tenant/t-1/event/e-2/enroll"
        )
    })

    it("never hands Keycloak a redirect_uri of its own", () => {
        const start = enrollmentStartUrl({clientBaseUrl: base}, "https://kc.example.com/x")!
        expect(start).not.toContain("redirect_uri")
        expect(start).not.toContain("/realms/")
        expect(start).not.toContain("/protocol/openid-connect/")
    })

    it("drops the base URL's query and a trailing slash", () => {
        expect(
            enrollmentStartUrl(
                {clientBaseUrl: "https://kiosk.example.com/tenant/a/event/b/login/?kiosk"},
                "https://kc.example.com/x"
            )
        ).toBe("https://kiosk.example.com/tenant/a/event/b/enroll")
    })

    it("keeps a path the portal is served under", () => {
        expect(
            enrollmentStartUrl(
                {clientBaseUrl: "https://example.com/vote/tenant/a/event/b/login"},
                "https://kc.example.com/x"
            )
        ).toBe("https://example.com/vote/tenant/a/event/b/enroll")
    })

    it("resolves a relative base URL against the page", () => {
        expect(
            enrollmentStartUrl(
                {clientBaseUrl: "/tenant/a/event/b/login"},
                "https://p.example.com/x"
            )
        ).toBe("https://p.example.com/tenant/a/event/b/enroll")
    })

    it("gives no link without an event login base URL", () => {
        for (const clientBaseUrl of [
            undefined,
            "",
            "https://portal.example.com/",
            "javascript:alert(1)//tenant/a/event/b/login",
        ]) {
            expect(enrollmentStartUrl({clientBaseUrl}, "https://kc.example.com/x")).toBeNull()
        }
    })

    it("carries nothing of this session", () => {
        const start = enrollmentStartUrl(
            {clientBaseUrl: base, scanovate: {caseId: "case-123", token: "tok"}} as {
                clientBaseUrl: string
            },
            "https://kc.example.com/x"
        )!
        for (const secret of [
            "execution",
            "tab_id",
            "session_code",
            "token",
            "client_data",
            "case",
        ]) {
            expect(start).not.toContain(secret)
        }
    })
})

describe("showsCenterStageTip", () => {
    it("shows only at the face check on an iPad, until the voter closes it", () => {
        expect(showsCenterStageTip(CaptureStage.Face, true, false)).toBe(true)
        expect(showsCenterStageTip(CaptureStage.Face, true, true)).toBe(false)
    })
    it("never shows on other devices or at other steps", () => {
        for (const stage of Object.values(CaptureStage)) {
            expect(showsCenterStageTip(stage, false, false)).toBe(false)
            if (stage !== CaptureStage.Face)
                expect(showsCenterStageTip(stage, true, false)).toBe(false)
        }
    })
})
