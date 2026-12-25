<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# `sequent-document-capture`

The camera part of the page that scans a document and a face. The crate `scan` makes the page and keeps the results, the
web package brings the element. Names are those of `kcContext.scanovate` in `packages/keycloak-ui`, so that the code there
can move over as it is.

## The page

- `kind`: `sequent-scan-capture`. The other two pages of the crate are plain forms: `sequent-scan-confirmation` and
  `sequent-scan-error`.
- `widget`: `{"element": "sequent-document-capture", "src": "scan/web/document-capture.js", "data": {..}}`.
- `form`: no fields, one button `action=retry` (start over), and `back=true` where the flow has a step before this one.
  Without scripts this is all there is: a scan cannot work then.

## `data`

```ts
interface DocumentCapture {
    /** The value of the document type that somebody chose, or "default". */
    documentType: string
    /** What people call it, in their language: "passport". */
    documentName: string
    attemptsLeft: number
    maxAttempts: number
    /** The camera that the scan of the document starts with. */
    documentCamera: "rear" | "front"
    /** Pages of the scanner service, for a frame with `allow="camera; fullscreen"`. The token is in the address. */
    ocr: {url: string}
    liveness: {url: string}
    /** Only if a photo is wanted of the person who holds the document. */
    holding?: {
        /** Takes the photo, see below. */
        url: string
        token: string
        /** How long the person holds still. */
        seconds: number
        /** Says whether the face was accepted. */
        livenessResult: {url: string; token: string}
    }
    /** Where the enrollment starts, for "open this in another browser". Missing if the client has no address. */
    clientBaseUrl?: string
    /** Texts by their key, in the language of the page: every `scanovate*` key that the element uses. */
    texts: Record<string, string>
}
```

Stages: document, face, (holding), then the answer. A reload makes new tokens, so the element starts again with the
document.

## What the element answers

One `CustomEvent("answer", {detail})`, whose names go out with the form:

| name | value |
| --- | --- |
| `action` | `capture` when all stages are done, `retry` to start over |
| `camera_requested` | `front` or `back` |
| `camera_facing` | `front`, `back` or `unknown` |
| `camera_label` | up to 100 characters |
| `camera_zoom` | `true` or `false` |
| `camera_detail`, `face_camera_detail` | up to 160 characters |
| `face_camera_label` | up to 100 characters |
| `device_ua`, `device_touch`, `device_ipad`, `device_orientation`, `device_desktop_site`, `device_ipad_browser` | as in `scanovate/device.ts` |

All but `action` may be missing. They are only for the log, and anything unexpected in them is dropped. The verdict never
comes from the browser.

## Messages of the frames

`{"type": "done"}` or `{"type": "error", "error_code": 1000..1016}`. Accept one only if `event.source` is the window of the
current frame and `event.origin` is the origin of its address.

## Addresses

Both take the token in the header `X-Capture-Token`, never in the address. Send no cookies (`credentials: "omit"`).

- `PUT {holding.url}`: the photo, a JPEG of at most 8 MiB, `Content-Type: image/jpeg`. The last one counts.
  `200` stored, `400` empty, `401` the token is unknown or over (start over), `413` too large, `415` not a JPEG.
- `GET {holding.livenessResult.url}`: `200 {"result": "passed" | "failed" | "pending"}`, also `pending` for an unknown token. Ask up to 8 times,
  500 ms apart, after the frame of the face says `done`; go on if it is still `pending`.

Every answer has `Cache-Control: no-store`. A token ends with its login attempt, after 30 minutes, or when the page is
loaded again.
