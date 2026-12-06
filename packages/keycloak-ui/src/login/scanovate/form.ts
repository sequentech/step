// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The form actions the scanovate-authenticator reads from the capture pages.
export enum CaptureAction {
    // Both Scanovate pages are done: Keycloak has the results server to server.
    Capture = "capture",
    // Start over with new one-time tokens, without using up an attempt.
    Retry = "retry",
}

export const ACTION_PARAM = "action"

// Which camera the document scan used, for Keycloak's log (no personal data).
export const CAMERA_REQUESTED_PARAM = "camera_requested"
export const CAMERA_FACING_PARAM = "camera_facing"
export const CAMERA_LABEL_PARAM = "camera_label"
export const CAMERA_ZOOM_PARAM = "camera_zoom"
export const CAMERA_DETAIL_PARAM = "camera_detail"

// The device and the face check's camera, for the same log line: a few known
// words and numbers, which Keycloak checks again.
export const DEVICE_UA_PARAM = "device_ua"
export const DEVICE_TOUCH_PARAM = "device_touch"
export const DEVICE_IPAD_PARAM = "device_ipad"
export const DEVICE_ORIENTATION_PARAM = "device_orientation"
export const DEVICE_DESKTOP_SITE_PARAM = "device_desktop_site"
export const DEVICE_IPAD_BROWSER_PARAM = "device_ipad_browser"
export const FACE_CAMERA_LABEL_PARAM = "face_camera_label"
export const FACE_CAMERA_DETAIL_PARAM = "face_camera_detail"
