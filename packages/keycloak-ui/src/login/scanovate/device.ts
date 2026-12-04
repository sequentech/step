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
 * The public start of the enrollment, as the voter's invitation opens it: the
 * realm's registration endpoint for the same client. Nothing of this session
 * (execution, tab, session code, token, case id) is in it, so a phone that
 * scans it starts an enrollment of its own.
 *
 * The user is only looked up and updated after the identity verification
 * (`lookup-and-update-user`), so an enrollment left at the face check on the
 * iPad leaves nothing behind that would block one started on the phone.
 */
export function enrollmentStartUrl(
    kcContext: {
        realm: {name: string}
        client: {clientId: string}
        url: {loginAction: string}
        // Where the client starts (context.ftl), the redirect of the new enrollment.
        clientBaseUrl?: string
    },
    pageUrl: string = window.location.href
): string {
    const action = new URL(kcContext.url.loginAction, pageUrl)
    // Keycloak may be served under a path (e.g. /auth): keep what comes before /realms/.
    const realms = action.pathname.indexOf("/realms/")
    const base = realms >= 0 ? action.pathname.slice(0, realms) : ""
    const start = new URL(
        `${base}/realms/${encodeURIComponent(kcContext.realm.name)}/protocol/openid-connect/registrations`,
        action.origin
    )
    start.searchParams.set("client_id", kcContext.client.clientId)
    start.searchParams.set("response_type", "code")
    start.searchParams.set("scope", "openid")
    const redirect = kcContext.clientBaseUrl
    if (redirect !== undefined && redirect !== "") {
        start.searchParams.set("redirect_uri", new URL(redirect, action.origin).href)
    }
    return start.href
}

/** Whether the capture page shows the iPad notice: only at the face check, on an iPad, until the voter goes on. */
export function showsIPadNotice(
    stage: CaptureStage,
    onIPad: boolean,
    acknowledged: boolean
): boolean {
    return stage === CaptureStage.Face && onIPad && !acknowledged
}
