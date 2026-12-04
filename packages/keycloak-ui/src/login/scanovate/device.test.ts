// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {enrollmentStartUrl, isIPad, showsIPadNotice} from "./device"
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
    const kcContext = {
        realm: {name: "tenant-1-event-2"},
        client: {clientId: "voting-portal"},
        url: {
            loginAction:
                "https://login.example.com/realms/tenant-1-event-2/login-actions/authenticate?session_code=abc&execution=def&client_id=voting-portal&tab_id=ghi&client_data=jkl",
        },
        clientBaseUrl: "https://voting.example.com/tenant/1/event/2/login",
    }

    it("is the public registration start of the same realm and client", () => {
        const start = new URL(enrollmentStartUrl(kcContext, "https://login.example.com/x"))
        expect(start.origin).toBe("https://login.example.com")
        expect(start.pathname).toBe(
            "/realms/tenant-1-event-2/protocol/openid-connect/registrations"
        )
        expect(start.searchParams.get("client_id")).toBe("voting-portal")
        expect(start.searchParams.get("redirect_uri")).toBe(kcContext.clientBaseUrl)
    })

    it("carries nothing of this session", () => {
        const start = enrollmentStartUrl(
            {...kcContext, scanovate: {caseId: "case-123", token: "tok"}} as typeof kcContext,
            "https://login.example.com/x"
        )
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

    it("keeps the path Keycloak is served under", () => {
        const start = enrollmentStartUrl(
            {
                ...kcContext,
                clientBaseUrl: undefined,
                url: {loginAction: "/auth/realms/r/login-actions/authenticate?execution=x"},
            },
            "https://kc.example.com/auth/realms/r/login-actions/authenticate"
        )
        expect(start).toBe(
            "https://kc.example.com/auth/realms/tenant-1-event-2/protocol/openid-connect/registrations?client_id=voting-portal&response_type=code&scope=openid"
        )
    })
})

describe("showsIPadNotice", () => {
    it("shows only at the face check on an iPad, until the voter goes on", () => {
        expect(showsIPadNotice(CaptureStage.Face, true, false)).toBe(true)
        expect(showsIPadNotice(CaptureStage.Face, true, true)).toBe(false)
    })
    it("never shows on other devices or at other steps", () => {
        for (const stage of Object.values(CaptureStage)) {
            expect(showsIPadNotice(stage, false, false)).toBe(false)
            if (stage !== CaptureStage.Face) expect(showsIPadNotice(stage, true, false)).toBe(false)
        }
    })
})
