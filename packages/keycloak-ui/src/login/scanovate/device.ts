// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {FaceCheckPolicy} from "./capture"
import {CaptureStage} from "./types"

type NavigatorLike = Pick<Navigator, "userAgent" | "platform" | "maxTouchPoints">

// iPadOS Safari sends a desktop Mac user agent; a Mac has no touch points.
export function isIPad(nav: NavigatorLike = navigator): boolean {
    return /\biPad\b/.test(nav.userAgent) || (nav.platform === "MacIntel" && nav.maxTouchPoints > 1)
}

/** How the face check runs here: guided on an iPad, as before everywhere else. */
export function faceCheckFor(nav: NavigatorLike = navigator): FaceCheckPolicy {
    return isIPad(nav) ? FaceCheckPolicy.Guided : FaceCheckPolicy.Direct
}

function systemOf(nav: NavigatorLike): string {
    const agent = nav.userAgent
    if (isIPad(nav)) return "ipad"
    if (/\b(iPhone|iPod)\b/.test(agent)) return "iphone"
    if (/\bAndroid\b/.test(agent)) return "android"
    if (/\bCrOS\b/.test(agent)) return "chromeos"
    if (/\bWindows\b/.test(agent)) return "windows"
    if (/Macintosh|Mac OS X/.test(agent)) return "mac"
    if (/Linux|X11/.test(agent)) return "linux"
    return "other"
}

function browserOf(agent: string): string {
    if (/SamsungBrowser\//.test(agent)) return "samsung"
    if (/\bEdg(?:e|A|iOS)?\//.test(agent)) return "edge"
    if (/Firefox\/|FxiOS\//.test(agent)) return "firefox"
    if (/OPR\/|OPiOS\//.test(agent)) return "opera"
    if (/; wv\)/.test(agent)) return "webview"
    if (/Chrome\/|CriOS\//.test(agent)) return "chrome"
    if (/Safari\//.test(agent)) return "safari"
    return "other"
}

/**
 * The kind of device and browser, such as "ipad-safari" or "android-samsung",
 * for Keycloak's log: a few known words, never the user agent itself.
 */
export function userAgentClass(nav: NavigatorLike = navigator): string {
    return `${systemOf(nav)}-${browserOf(nav.userAgent)}`
}

/** What the browser tells of the device. */
export type DeviceSignals = NavigatorLike & {
    // Chromium's user agent data; other browsers have none.
    userAgentData?: {mobile?: boolean; platform?: string}
}

// The user agent Chrome on Android sends for "Desktop site": a Linux
// desktop's, or behind one of its flags a Chromebook's.
const DESKTOP_X86 = /\bX11; (?:Linux|CrOS) x86_64\b/
// Android's platform, which Desktop site leaves as it is: "Linux armv81" as
// Chrome reduces it, or the real ARM processor. Desktops and laptops report
// "Linux x86_64", Macs and iPads "MacIntel" or "iPad".
const ANDROID_PLATFORM = /^Linux (?:arm|aarch64)/i

/**
 * Whether this is an Android tablet showing the desktop site, which keeps
 * the face check from starting. Chrome then sends a desktop's user agent but
 * still reports the tablet's ARM processor (or, behind a flag, Android) as
 * its platform, which no desktop, laptop or Chromebook does with an x86_64
 * user agent. iPads, which show themselves as a Mac, are never taken for one.
 */
export function showsDesktopSite(device: DeviceSignals = navigator): boolean {
    try {
        if (isIPad(device) || device.userAgentData?.mobile === true) return false
        const agent = device.userAgent
        if (!DESKTOP_X86.test(agent) || /\bAndroid\b/.test(agent)) return false
        if (!(device.maxTouchPoints > 1)) return false
        // Every Chromebook, ARM ones too, sends the user agent of Chrome's
        // flagged Android one: only Chrome saying Android tells them apart.
        if (/\bCrOS\b/.test(agent)) return device.userAgentData?.platform === "Android"
        return (
            ANDROID_PLATFORM.test(device.platform) || device.userAgentData?.platform === "Android"
        )
    } catch {
        return false
    }
}

/** The desktop site check, as the capture page went through it. */
export enum DesktopSite {
    /** Nothing to ask: not a tablet showing the desktop site. */
    No = "no",
    /** A tablet showing the desktop site: the voter is asked to turn it off. */
    Found = "found",
    /** Found, and the voter chose to go on as it is. */
    Continued = "continued",
}

export function desktopSiteFor(device?: DeviceSignals): DesktopSite {
    return showsDesktopSite(device) ? DesktopSite.Found : DesktopSite.No
}

/** What the browser tells of an iPad: Safari also has `standalone`. */
export type IPadSignals = NavigatorLike & {standalone?: boolean}

/**
 * Whether this is an iPad in a browser the face check works poorly in:
 * Safari, which has `standalone` in both of its modes, or Chrome without
 * Request Desktop Site, which sends an iPad's user agent. Chrome with it on
 * sends a Mac's and has no `standalone`.
 */
export function needsChromeDesktopSite(device: IPadSignals = navigator): boolean {
    try {
        if (!isIPad(device)) return false
        return /\biPad\b/.test(device.userAgent) || device.standalone !== undefined
    } catch {
        return false
    }
}

/** The iPad browser check, as the capture page went through it. */
export enum IPadBrowser {
    /** Nothing to ask: not an iPad, or Chrome with Request Desktop Site on. */
    No = "no",
    /** Safari, or Chrome without Request Desktop Site: the voter is asked to switch. */
    Found = "found",
    /** Found, and the voter chose to go on as it is. */
    Continued = "continued",
}

export function iPadBrowserFor(device?: IPadSignals): IPadBrowser {
    return needsChromeDesktopSite(device) ? IPadBrowser.Found : IPadBrowser.No
}

/** How the screen is turned, as the browser tells it. */
export type Orientation = OrientationType | "portrait" | "landscape" | "unknown"

const SCREEN_ORIENTATIONS: readonly string[] = [
    "portrait-primary",
    "portrait-secondary",
    "landscape-primary",
    "landscape-secondary",
]

type OrientationView = {
    screen?: {orientation?: {type?: unknown}}
    matchMedia?: (query: string) => {matches: boolean}
}

/**
 * How the screen is turned: the screen's own word where the browser has one,
 * else the window's shape, else unknown.
 */
export function orientationOf(view: OrientationView = window): Orientation {
    try {
        const type = view.screen?.orientation?.type
        if (typeof type === "string" && SCREEN_ORIENTATIONS.includes(type)) {
            return type as OrientationType
        }
        if (view.matchMedia === undefined) return "unknown"
        return view.matchMedia("(orientation: portrait)").matches ? "portrait" : "landscape"
    } catch {
        return "unknown"
    }
}

/**
 * Where a voter starts the enrollment on another device: the voting portal's
 * enrollment link, the very link the invitation sends
 * (`<portal>/tenant/<tenant>/event/<event>/enroll`, `get_auth_url` in
 * sequent-core). The portal opens Keycloak's registration itself, with a
 * `redirect_uri` the client allows and its own state and PKCE, so the phone
 * comes back to the portal signed in.
 *
 * It is made from the client's base URL, which the realm sets to the event's
 * login page in the portal (`<portal>/tenant/<tenant>/event/<event>/login`).
 * Without such a base URL there is no link (null): a hand-made Keycloak
 * registration URL failed with "Invalid parameter: redirect_uri"
 * (sequentech/meta#15697) and, without state or PKCE, could not have signed
 * the voter in anyway.
 *
 * Nothing of this session (execution, tab, session code, token, case id) is
 * in it. The user is only looked up and updated after the identity
 * verification (`lookup-and-update-user`), so an enrollment left here leaves
 * nothing behind that would block one started on the phone.
 */
export function enrollmentStartUrl(
    kcContext: {
        // Where the client starts (context.ftl): the event's login page in the portal.
        clientBaseUrl?: string
    },
    pageUrl: string = window.location.href
): string | null {
    const base = kcContext.clientBaseUrl
    if (base === undefined || base === "") return null
    let url: URL
    try {
        url = new URL(base, pageUrl)
    } catch {
        return null
    }
    const event = /^(.*\/tenant\/[^/]+\/event\/[^/]+)(?:\/(?:login|enroll))?\/?$/.exec(url.pathname)
    if (event === null || (url.protocol !== "https:" && url.protocol !== "http:")) return null
    return new URL(`${event[1]}/enroll`, url.origin).href
}

/**
 * Whether the face check shows the Center Stage tip: at the face check, on an
 * iPad, until the voter closes it. A tip only, under the camera: iPads are
 * supported and nothing waits for it.
 */
export function showsCenterStageTip(
    stage: CaptureStage,
    onIPad: boolean,
    dismissed: boolean
): boolean {
    return stage === CaptureStage.Face && onIPad && !dismissed
}
