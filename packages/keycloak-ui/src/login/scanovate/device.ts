// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {CaptureStage} from "./types"

// iPadOS Safari sends a desktop Mac user agent; a Mac has no touch points.
export function isIPad(
    nav: Pick<Navigator, "userAgent" | "platform" | "maxTouchPoints"> = navigator
): boolean {
    return /\biPad\b/.test(nav.userAgent) || (nav.platform === "MacIntel" && nav.maxTouchPoints > 1)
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
