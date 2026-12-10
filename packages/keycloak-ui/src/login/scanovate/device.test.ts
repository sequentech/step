// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {FaceCheckPolicy} from "./capture"
import {
    DesktopSite,
    desktopSiteFor,
    enrollmentStartUrl,
    faceCheckFor,
    IPadBrowser,
    iPadBrowserFor,
    isIPad,
    needsChromeDesktopSite,
    orientationOf,
    showsCenterStageTip,
    showsDesktopSite,
    userAgentClass,
    type DeviceSignals,
} from "./device"
import {CaptureStage} from "./types"

const IPAD_UA =
    "Mozilla/5.0 (iPad; CPU OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1"
const MAC_UA =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15"
// Chrome on an iPad, with Request desktop site on (Desktop Safari's user agent
// with CriOS added) and off.
const IPAD_CHROME_DESKTOP_UA =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131 Version/18.2 Safari/605.1.15"
const IPAD_CHROME_UA =
    "Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1"
// Edge on an iPad, which asks for the desktop site, and Firefox on an iPad
// asking for the mobile site.
const IPAD_EDGE_UA =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 EdgiOS/131.0.2903.68 Safari/605.1.15"
const IPAD_FIREFOX_UA =
    "Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/133.0 Mobile/15E148 Safari/605.1.15"
const IPHONE_CHROME_UA =
    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1"
const ANDROID_UA =
    "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
const IPHONE_UA =
    "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1"
const SAMSUNG_UA =
    "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/25.0 Chrome/121.0.0.0 Safari/537.36"
const WEBVIEW_UA =
    "Mozilla/5.0 (Linux; Android 14; SM-X710 Build/UP1A.231005.007; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/126.0.6478.71 Safari/537.36"
// Chrome on an Android tablet with "Desktop site" on.
const DESKTOP_SITE_UA =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
const WINDOWS_UA =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
const EDGE_UA =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36 Edg/126.0.2592.68"
const FIREFOX_UA = "Mozilla/5.0 (X11; Linux x86_64; rv:127.0) Gecko/20100101 Firefox/127.0"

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

describe("faceCheckFor", () => {
    it("guides the face check on an iPad, however it reports itself", () => {
        expect(faceCheckFor({userAgent: IPAD_UA, platform: "iPad", maxTouchPoints: 5})).toBe(
            FaceCheckPolicy.Guided
        )
        expect(faceCheckFor({userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 5})).toBe(
            FaceCheckPolicy.Guided
        )
    })

    it("leaves every other device as before", () => {
        for (const nav of [
            {userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 0},
            {userAgent: ANDROID_UA, platform: "Linux armv8l", maxTouchPoints: 5},
            {userAgent: DESKTOP_SITE_UA, platform: "Linux x86_64", maxTouchPoints: 5},
            {userAgent: WINDOWS_UA, platform: "Win32", maxTouchPoints: 10},
        ]) {
            expect(faceCheckFor(nav)).toBe(FaceCheckPolicy.Direct)
        }
    })
})

describe("userAgentClass", () => {
    const of = (userAgent: string, platform = "", maxTouchPoints = 0) =>
        userAgentClass({userAgent, platform, maxTouchPoints})

    it("names the device and the browser, never more of the user agent", () => {
        expect(of(MAC_UA, "MacIntel", 5)).toBe("ipad-safari")
        expect(of(IPAD_UA, "iPad", 5)).toBe("ipad-safari")
        expect(of(IPAD_CHROME_UA, "iPad", 5)).toBe("ipad-chrome")
        expect(of(IPHONE_UA, "iPhone", 5)).toBe("iphone-safari")
        expect(of(ANDROID_UA, "Linux armv8l", 5)).toBe("android-chrome")
        expect(of(SAMSUNG_UA, "Linux armv8l", 5)).toBe("android-samsung")
        expect(of(WEBVIEW_UA, "Linux armv8l", 5)).toBe("android-webview")
        expect(of(MAC_UA, "MacIntel", 0)).toBe("mac-safari")
        expect(of(WINDOWS_UA, "Win32", 10)).toBe("windows-chrome")
        expect(of(EDGE_UA, "Win32", 0)).toBe("windows-edge")
        expect(of(FIREFOX_UA, "Linux x86_64", 0)).toBe("linux-firefox")
    })

    it("shows Chrome's desktop site on a tablet as a Linux desktop", () => {
        expect(of(DESKTOP_SITE_UA, "Linux x86_64", 5)).toBe("linux-chrome")
    })

    it("falls back to other for what it doesn't know", () => {
        expect(of("")).toBe("other-other")
        expect(of("curl/8.0\n")).toBe("other-other")
    })
})

describe("orientationOf", () => {
    const media = (portrait: boolean) => (query: string) => ({
        matches: query === "(orientation: portrait)" ? portrait : !portrait,
    })

    it("reads the screen's orientation", () => {
        expect(orientationOf({screen: {orientation: {type: "portrait-primary"}}})).toBe(
            "portrait-primary"
        )
        expect(orientationOf({screen: {orientation: {type: "landscape-secondary"}}})).toBe(
            "landscape-secondary"
        )
    })

    it("falls back to the window's shape where the screen doesn't tell", () => {
        expect(orientationOf({screen: {}, matchMedia: media(true)})).toBe("portrait")
        expect(
            orientationOf({screen: {orientation: {type: "sideways"}}, matchMedia: media(false)})
        ).toBe("landscape")
    })

    it("is unknown when nothing tells", () => {
        expect(orientationOf({})).toBe("unknown")
        expect(
            orientationOf({
                matchMedia: () => {
                    throw new Error("no media queries")
                },
            })
        ).toBe("unknown")
    })
})

describe("showsDesktopSite", () => {
    // What Chrome on Android sends with "Desktop site" behind one of its flags.
    const CHROMEOS_UA =
        "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
    // Chrome on an Android tablet with the mobile site, as reduced.
    const ANDROID_TABLET_UA =
        "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
    const ARM_LINUX_UA = "Mozilla/5.0 (X11; Linux aarch64; rv:127.0) Gecko/20100101 Firefox/127.0"

    const devices: [string, DeviceSignals, boolean][] = [
        [
            "an Android tablet showing the desktop site",
            {
                userAgent: DESKTOP_SITE_UA,
                platform: "Linux armv81",
                maxTouchPoints: 5,
                userAgentData: {mobile: false, platform: "Linux"},
            },
            true,
        ],
        [
            "an ARM touch Chromebook, which sends Chrome's flagged Android user agent",
            {
                userAgent: CHROMEOS_UA,
                platform: "Linux armv8l",
                maxTouchPoints: 10,
                userAgentData: {mobile: false, platform: "Chrome OS"},
            },
            false,
        ],
        [
            "the same with Android's reduced platform, where Chrome doesn't tell Android",
            {
                userAgent: CHROMEOS_UA,
                platform: "Linux armv81",
                maxTouchPoints: 10,
                userAgentData: {mobile: false, platform: "Chrome OS"},
            },
            false,
        ],
        [
            "an Android tablet with Chrome's Chromebook user agent, where Chrome tells Android",
            {
                userAgent: CHROMEOS_UA,
                platform: "Linux x86_64",
                maxTouchPoints: 10,
                userAgentData: {mobile: false, platform: "Android"},
            },
            true,
        ],
        [
            "the same in a browser without user agent data",
            {userAgent: DESKTOP_SITE_UA, platform: "Linux aarch64", maxTouchPoints: 5},
            true,
        ],
        [
            "an Android tablet showing the mobile site",
            {
                userAgent: ANDROID_TABLET_UA,
                platform: "Linux armv81",
                maxTouchPoints: 5,
                userAgentData: {mobile: false, platform: "Android"},
            },
            false,
        ],
        [
            "an Android phone",
            {
                userAgent: ANDROID_UA,
                platform: "Linux armv81",
                maxTouchPoints: 5,
                userAgentData: {mobile: true, platform: "Android"},
            },
            false,
        ],
        [
            "a phone that says it is mobile whatever its user agent",
            {
                userAgent: DESKTOP_SITE_UA,
                platform: "Linux armv81",
                maxTouchPoints: 5,
                userAgentData: {mobile: true, platform: "Android"},
            },
            false,
        ],
        [
            "a Windows laptop with a touch screen",
            {
                userAgent: WINDOWS_UA,
                platform: "Win32",
                maxTouchPoints: 10,
                userAgentData: {mobile: false, platform: "Windows"},
            },
            false,
        ],
        ["a Mac", {userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 0}, false],
        [
            "an iPad in Safari, which shows itself as a Mac",
            {userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 5},
            false,
        ],
        [
            "an iPad in Safari asking for the mobile site",
            {userAgent: IPAD_UA, platform: "iPad", maxTouchPoints: 5},
            false,
        ],
        [
            "an iPad in Chrome with Request desktop site on",
            {userAgent: IPAD_CHROME_DESKTOP_UA, platform: "MacIntel", maxTouchPoints: 5},
            false,
        ],
        [
            "an iPad in Chrome with Request desktop site off",
            {userAgent: IPAD_CHROME_UA, platform: "iPad", maxTouchPoints: 5},
            false,
        ],
        [
            "a touch device that says MacIntel, whatever its user agent",
            {
                userAgent: DESKTOP_SITE_UA,
                platform: "MacIntel",
                maxTouchPoints: 5,
                userAgentData: {mobile: false, platform: "Android"},
            },
            false,
        ],
        [
            "a Linux desktop",
            {
                userAgent: DESKTOP_SITE_UA,
                platform: "Linux x86_64",
                maxTouchPoints: 0,
                userAgentData: {mobile: false, platform: "Linux"},
            },
            false,
        ],
        [
            "a Linux kiosk with only a touch screen",
            {
                userAgent: DESKTOP_SITE_UA,
                platform: "Linux x86_64",
                maxTouchPoints: 10,
                userAgentData: {mobile: false, platform: "Linux"},
            },
            false,
        ],
        [
            "a Chromebook tablet",
            {
                userAgent: CHROMEOS_UA,
                platform: "Linux x86_64",
                maxTouchPoints: 10,
                userAgentData: {mobile: false, platform: "Chrome OS"},
            },
            false,
        ],
        [
            "an ARM Linux desktop",
            {userAgent: ARM_LINUX_UA, platform: "Linux aarch64", maxTouchPoints: 0},
            false,
        ],
        ["a browser that tells nothing", {userAgent: "", platform: "", maxTouchPoints: 0}, false],
    ]

    for (const [name, device, shown] of devices) {
        it(`${shown ? "finds" : "leaves alone"} ${name}`, () => {
            expect(showsDesktopSite(device)).toBe(shown)
            expect(desktopSiteFor(device)).toBe(shown ? DesktopSite.Found : DesktopSite.No)
        })
    }
})

describe("needsChromeDesktopSite", () => {
    // Every browser on an iPad is WebKit, which has `standalone` in all of them.
    const devices: [string, DeviceSignals & {standalone?: boolean}, boolean][] = [
        [
            "Chrome on an iPad with Request Desktop Site off",
            {userAgent: IPAD_CHROME_UA, platform: "iPad", maxTouchPoints: 5, standalone: false},
            true,
        ],
        [
            "Safari on an iPad, which shows itself as a Mac",
            {userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 5, standalone: false},
            false,
        ],
        [
            "Safari on an iPad asking for the mobile site",
            {userAgent: IPAD_UA, platform: "iPad", maxTouchPoints: 5, standalone: false},
            false,
        ],
        [
            "Edge on an iPad, which asks for the desktop site",
            {userAgent: IPAD_EDGE_UA, platform: "MacIntel", maxTouchPoints: 5, standalone: false},
            false,
        ],
        [
            "Firefox on an iPad asking for the mobile site",
            {userAgent: IPAD_FIREFOX_UA, platform: "iPad", maxTouchPoints: 5, standalone: false},
            false,
        ],
        [
            "Chrome on an iPad with Request Desktop Site on",
            {
                userAgent: IPAD_CHROME_DESKTOP_UA,
                platform: "MacIntel",
                maxTouchPoints: 5,
                standalone: false,
            },
            false,
        ],
        [
            "Chrome on an iPad with Request Desktop Site on, with Chrome's full version",
            {
                userAgent: IPAD_CHROME_DESKTOP_UA.replace("CriOS/131", "CriOS/131.0.6778.73"),
                platform: "MacIntel",
                maxTouchPoints: 5,
                standalone: false,
            },
            false,
        ],
        [
            "Chrome on an iPhone",
            {
                userAgent: IPHONE_CHROME_UA,
                platform: "iPhone",
                maxTouchPoints: 5,
                standalone: false,
            },
            false,
        ],
        [
            "Safari on an iPhone",
            {userAgent: IPHONE_UA, platform: "iPhone", maxTouchPoints: 5, standalone: false},
            false,
        ],
        [
            "Chrome on a desktop",
            {userAgent: WINDOWS_UA, platform: "Win32", maxTouchPoints: 0},
            false,
        ],
        ["a Mac", {userAgent: MAC_UA, platform: "MacIntel", maxTouchPoints: 0}, false],
        [
            "an Android tablet",
            {userAgent: ANDROID_UA, platform: "Linux armv81", maxTouchPoints: 5},
            false,
        ],
        [
            "an Android tablet showing the desktop site",
            {userAgent: DESKTOP_SITE_UA, platform: "Linux armv81", maxTouchPoints: 5},
            false,
        ],
        ["a browser that tells nothing", {userAgent: "", platform: "", maxTouchPoints: 0}, false],
    ]

    for (const [name, device, asked] of devices) {
        it(`${asked ? "asks" : "leaves alone"} ${name}`, () => {
            expect(needsChromeDesktopSite(device)).toBe(asked)
            expect(iPadBrowserFor(device)).toBe(asked ? IPadBrowser.Found : IPadBrowser.No)
        })
    }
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
