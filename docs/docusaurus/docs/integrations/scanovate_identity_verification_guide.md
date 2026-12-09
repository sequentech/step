---
id: scanovate_identity_verification_guide
title: Scanovate Identity Verification
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Scanovate Identity Verification

## Overview

Sequent can verify a voter's identity during enrollment with the
[Scanovate](https://www.scanovate.com/) services, hosted on our own
infrastructure. The voter scans their identity document and then their face in
Scanovate's own capture pages, embedded in Keycloak's: OCR reads the document,
and Liveness Plus checks that they are a live person in front of the camera.
Then, unless the realm turns it off, the voter takes a photo of themselves
holding the document on Keycloak's page. Keycloak compares their live face with
the portrait on the document and with the photo holding it, checks
what OCR read against rules you configure, stores the extracted data and asks
the voter to confirm it.

Nothing is sent to any third party: every check runs on Scanovate software we
host ourselves, and we own the flow. Scanovate's B-Trust cloud, which used to
read the document, is no longer used.

| Check | Service | Called by |
| --- | --- | --- |
| The document's details (name, date of birth, number, nationality, expiry), its machine readable zone (MRZ) and its portrait | OCR, in its own capture page | The capture page embeds it; OCR posts the result to Keycloak |
| The voter is a live person (not a photo, a screen, a mask or a deepfake) and the frames come from a real camera (not a virtual camera or a tampered browser) | Liveness Plus, in its own capture page, with its presentation (PAD) and injection (IAD) attack detection servers | The capture page embeds it; Liveness Plus posts the verdict to Keycloak |
| The document is physical: not shown on a screen, a printed copy, a replaced portrait or an edited image | Document Liveness, with the photo OCR read the document from | Keycloak |
| The live face matches the portrait on the document | Face Match | Keycloak |
| The live face matches the photo of the voter holding the document (`holding-photo`) | Face Match | Keycloak; the capture page takes the photo and uploads it to Keycloak |

[Scanovate On-Premise Services](scanovate_on_premise_guide.md) describes how
to get the images, run them, configure them and the contract with each one.

The integration is the `scanovate-authenticator` Keycloak authenticator and the
capture page of the React login themes (`packages/keycloak-ui`). It replaces the
previous Inetum integration.

## How it works

```mermaid
sequenceDiagram
    participant V as Voter browser
    participant K as Keycloak (scanovate-authenticator)
    participant O as OCR
    participant L as Liveness Plus
    participant F as Face Match
    K->>V: capture page (document type, attempts, URLs of the OCR and Liveness Plus pages with one-time tokens)
    V->>O: OCR's page in an iframe: the voter scans the document
    O->>K: token check, then the result (fields, checks, portrait), server to server
    V->>L: Liveness Plus's page in an iframe: the voter's face
    L->>K: token check, then the verdict and the live face, server to server
    V->>K: PUT identity-verification/capture/holding (photo holding the document, one-time token)
    V->>K: POST login actions URL (action=capture)
    K->>K: wait for both results, reject unless they passed
    K->>F: compare the live face with the document's portrait, then with the holding photo
    K->>K: validate the rules on what OCR read, store the attributes
    K->>V: confirmation or error page
```

1. Keycloak renders the capture page with a new case id of its own, and a
   one-time token for each service, in the URLs of their pages:
   `<liveness-url>/ocr/?ocr_type=…&case_id=…&token=…` and
   `<liveness-url>/liveness/?case_id=…&token=…`.
2. The page embeds OCR's page, which checks its token with Keycloak and guides
   the voter through the scan of their document. OCR posts what it read, its
   checks and the portrait cropped from the document to Keycloak, server to
   server, and tells the page it is done (`postMessage`).
3. The page then embeds Liveness Plus's page, which does the same for the
   voter's face: it guides them, runs PAD and IAD on its frames, and posts the
   verdict and the live face to Keycloak.
4. With `holding-photo` `REQUIRED`, the page then opens the camera itself: the
   voter holds their document open next to their face and keeps still. The
   page compares small grayscale samples of successive frames, counts down the
   `video-seconds` holding time while the image stays still, and takes the
   photo by itself; there is no shutter button. The shake of a hand holding
   the device, a voter's sway in front of a tablet on a stand, and the camera
   adjusting its exposure count as still. Once the image has been still for
   half a second, a shorter movement only pauses the count, and a longer one
   starts it again. The
   voter checks the photo or has it taken again, and the page uploads it as a JPEG to
   `/realms/<realm>/identity-verification/capture/holding` with the page's
   one-time token in the `X-Capture-Token` header.
5. Once that is done, the page posts `action=capture`.
6. Keycloak rejects the attempt unless OCR read the document and found its
   portrait and the photo it read it from, Document Liveness finds that photo
   shows a physical document, and the liveness, presentation attack and
   injection attack checks all passed.
7. Keycloak compares the live face with the portrait with Face Match, and then
   with the holding photo. A capture without the photo gets a retryable
   `scanovateCaptureInvalidError`, without using up an attempt.
8. Only then, Keycloak validates what OCR read with the realm's rules and
   stores the voter's data, which later steps compare with the voter registry.

Some design decisions to be aware of:

- **The browser is never trusted.** The messages of the embedded pages only
  move the capture page on. What OCR read, the portrait, the liveness verdict
  and the live face all reach Keycloak from the services, server to server, in
  callbacks that carry a secret the browser never sees.
- **Scanovate's own pages.** The document scan and the face check run in
  OCR's and Liveness Plus's own capture pages, themed with the colours and fonts
  of the login theme (see
  [Theming](scanovate_on_premise_guide.md#theming)). Injection attack detection
  needs the frames encrypted by Liveness Plus's own page. Keycloak's Content
  Security Policy only allows framing its own origin, so the authenticator adds
  the origin of `liveness-url` to `frame-src` on the capture page. Only the
  holding photo is taken by the capture page itself, after the face check:
  Scanovate's pages take no free photo. It isn't protected by Scanovate's
  presentation and injection attack detection, so it adds a check of who holds
  the document, not of how the face reached the camera.
- **Needs a React login theme.** The capture page is part of the React login
  themes (`packages/keycloak-ui`), e.g. `sequent-ui-voting`, which the Keycloak
  image ships (see
  [React login and OTP development](../07-developers/06-keycloak/developers_keycloak.md#react-login-and-otp-development)).
  The authenticator also ships a FreeMarker `scanovate-capture.ftl`, but it only
  tells the voter that the step needs that theme (`scanovateCaptureThemeRequired`).
- **No vendor names on the wire.** The voter's browser sees every request to
  Keycloak, so the services' pages are served under `/biometric/ocr/` and
  `/biometric/liveness/`, and Keycloak's endpoints for the services under
  `identity-verification`: none names the provider behind them. Keep any new
  browser-facing path, header or parameter just as generic.
- **One design from the form to the outcome.** The enrollment form is step 1 of
  4 and shares the card, progress bar and header of the identity verification
  pages; so do the pages that end an enrollment (enrolled, manual verification
  required, disapproved, already validated), with every step done.
- **Outlines for the photo holding the document.** Over the camera, a faint
  oval shows where the face goes and, next to it, the outline of the document
  at the size of a real one held next to that face: a passport's photo page,
  or a card for the document types that are cards (`driversLicense`,
  `philSysID`, `iBP`). They are drawn over the camera only, so neither the
  photo nor the samples of the stillness check include them.
- **The camera steps share one layout.** The document scan, the face check
  and the photo holding the document each cover the whole window, so the
  camera is what the voter sees from the start of a step and the layout
  doesn't change between steps. The face check needs it: in a frame more than
  about 160 px narrower or shorter than the window its capture takes the
  difference for open developer tools and refuses to start (client error
  1012). A step is left with its close button, which leads to the card that
  offers **Try again**, **Start over** and **Back**. A small mark over a corner
  of the camera (`.auth-fullscreen-brand`: the logo and the portal's name)
  says whose page it is; a realm restyles it with its login CSS
  (`loginCustomCss`), as it does the header. The mark is as wide as what the
  realm puts in it, short of the close button, and the page measures it as
  drawn. It stays in the top left corner on every window. On the document scan
  Scanovate's page takes the whole window, its camera filling it, and the mark
  is only its symbol: a realm's seal, or the logo. The seal is 48 px on a
  phone, as big as the camera switch across from it at the top right, so both
  stay above Scanovate's title; on a tablet it is 80 px. A realm's CSS draws
  the seal in the mark's `::before`, without `!important`, so that the page
  can size it there. A note, when there is one, takes a strip of its own under
  the camera. On the photo holding the document the camera switch sits under the mark, and the
  step's title and instructions below it on a translucent panel (beside it on
  a phone held sideways). A realm whose CSS moves the mark to the bottom keeps
  the page's own messages above it. A realm no longer needs to say how tall its
  mark is (`--auth-fullscreen-brand-height` is only used until the page has
  measured it).
- **Desktop site off on Android tablets.** With Chrome's *Desktop site* on, a
  tablet presents itself as a desktop computer and the face check can't start.
  Turn it off on every enrollment tablet, in Chrome's ⋮ menu or in Settings >
  Site settings > Desktop site; Chrome has no enterprise policy for it, so it
  is set on each tablet by hand. When the capture page finds it on (an Android
  device that says it is a desktop with a touchscreen; never an iPad), it asks
  the voter, before any camera opens, to turn it off and hold the tablet
  upright. **Check again** starts over with new tokens (`action=retry`), which
  doesn't use up an attempt, and **Continue anyway** goes on, so a wrong guess
  never keeps a voter out. Keycloak logs what the page found (`no`, `found` or
  `continued`, anything else as `unknown`) as `desktop_site` on the
  `record: ocr camera` line and on a start over.
- **Request Desktop Site in Chrome on iPads.** Only Chrome on an iPad without
  *Request Desktop Site* (an iPad user agent with `CriOS`) is asked, before
  any camera opens, to turn it on in Chrome's ⋯ menu, with the same **Check
  again** and **Continue anyway**. Safari, in either of its modes, and every
  other browser go straight to the face check: nobody is asked to switch
  browsers. The Center Stage tip of the face check mentions Request Desktop
  Site only to those Chrome voters who chose **Continue anyway**. With
  `holding-photo` `REQUIRED`, an iPad offers a failed face check once more,
  with how to frame the face. A camera the voter didn't allow has a card of
  its own that says where to allow it.
- **The device on the log line.** With `desktop_site`, Keycloak logs on the
  `record: ocr camera` line, and on a start over from the Desktop site or
  iPad browser card, what the page tells of the device: `ipad_browser` (the
  iPad check, in the same words as `desktop_site`), `device` (the kind of
  device and browser, such as `ipad-chrome`), `touch` (its touch points),
  `ipad`, `orientation`, and the face check's camera (`face_label`,
  `face_detail`) where the page could see it. Only the page's own words and
  small numbers are kept, anything else as `unknown`; nothing of the voter is
  logged.
- **Buttons stay in view.** The buttons that move the voter on (Register on
  the enrollment form, Start, Submit on the code page, Confirm and enroll, Try
  again) and the submit button of every FreeMarker form stay at the bottom of
  the viewport while the page scrolls, so a long page on a phone never hides
  them.
- **Confirmation always posts its action.** The confirmation page disables its
  buttons once submitted. Some browsers apply that before collecting the form,
  which would leave out the clicked button, so the page also posts the chosen
  action (`confirm` or `retry`) in a field of its own.
- **Fail closed.** Unknown rule types, malformed rules, document types without
  validation rules or without an OCR type, and missing service settings reject
  the verification instead of skipping checks.
- **Confirmation is guarded.** The confirmation page only completes the step if
  this step completed a verification in the same authentication session and is
  waiting for its confirmation (auth note `scanovate-confirmation-case`, which
  no form can set). A `user-status` note alone doesn't confirm: it is a profile
  attribute, which a form could submit.
- **Attempts.** An unreadable document (an OCR result that didn't complete, a
  side it couldn't read, no portrait, or a photo Document Liveness can't
  check), a document that isn't physical (`scanovateDocumentAuthenticationError`),
  a failed liveness check, a face that
  doesn't match or can't be found (on the document or in the holding photo), and
  a failed rule each use up an attempt. Once
  the attempts of the authentication session reach `max-attempts`, no new
  capture starts, whether through **Retry**, a page refresh, a forged
  confirmation or a capture posted without one: the voter gets
  `scanovateMaxRetriesError` without a retry button.
- **Errors of the services aren't attempts.** If OCR or Liveness Plus doesn't
  post its result within `liveness-result-wait-seconds`, or Document Liveness
  or Face Match can't be reached or can't process an image, the voter gets a retryable
  `scanovateInternalError`.
- **Problems in a page aren't attempts.** When an embedded page reports an
  error (no camera, a denied permission, an expired session, the page closed),
  the capture page explains it and offers **Try again**, which opens the page
  again, a new session with the same token (each token allows 3 sessions), and
  **Start over**, which asks Keycloak for new tokens (`action=retry`). An
  invalid token only offers **Start over**. The holding photo's problems (no
  camera, a failed upload, an expired upload token) are handled the same way.
- **Refresh.** Reloading the capture page renders it again for the same case,
  with new one-time tokens.
- **Nothing is stored but the result.** The portrait, the photo of the
  document, what OCR read, the live face and the holding photo live in Keycloak's single-use object store until
  the capture is checked (at most 30 minutes), and are discarded then; the other images,
  screenshots and frames of the results are never kept. OCR and Liveness Plus
  keep their sessions in memory for 5 minutes, and Document Liveness and Face
  Match keep nothing.
  Keycloak stores the attributes the voter confirms, and logs and adds to its
  events the case id, the outcome and the face similarity
  (`scanovate_case_id`, `scanovate_face_match_document`,
  `scanovate_face_match_holding`), never an image.

On success the auth note named by `user-status`
(`sequent.read-only.id-card-number-validated` by default) is set to `VERIFIED`.
Later flow steps rely on it, e.g. the `already-validated` conditional and
`lookup-and-update-user`, which copies it into the user.

Once the voter confirms (or right away, when nothing is stored to confirm), the
step also sets the `identity-method` auth note to `VERIFIED`, which
`lookup-and-update-user` forwards to the [approval
matrix](../07-developers/08-windmill/03-approval-matrix.md#identity-method).
Starting the step over, a retry, a failed check, a service error or reaching
`max-attempts` removes it. A voter skipped as already verified (by the
`user-status` attribute) gets no `identity-method`.

The capture page receives a `scanovate` attribute with `documentType`,
`attemptsLeft`, `maxAttempts`, `documentCamera` (`rear` or `front`), `ocr` and `liveness`, each with the `url` of
the page to embed, one-time token and case id included, and, with
`holding-photo` `REQUIRED`, `holding` with the `url` and `token` of the
upload and the holding time in `seconds`. The error page receives `attemptsLeft`, and the confirmation
page receives `storedAttributes` as a list of `{key, value, type}` and
`documentType`.

## Configuration

Add a `scanovate-authenticator` execution to the registration flow, after the
steps that collect the document type, and configure it:

| Key | Description | Default |
| --- | --- | --- |
| `ocr-types` | JSON keyed by document type (the value of the `doc-id-type` auth note), with a `default` key for any other type, of how the OCR service reads it (the `ocr_type` of its page), e.g. `{"philippinePassport": "passport"}`. See [Document types](#document-types). | `{"default": "passport"}` |
| `liveness-url` | Base URL of the OCR and Liveness Plus pages as the voter's browser reaches them, `https://<keycloak host>/biometric` in our deployments. The capture page embeds `<liveness-url>/ocr/` and `<liveness-url>/liveness/`. | |
| `liveness-secret` | Secret that OCR and Liveness Plus send as the `secret` query parameter of their `token_verification_url` and `callback_url`. The same for both services. | |
| `liveness-result-wait-seconds` | How long to wait for the result callback of OCR or Liveness Plus once the voter is done. | `15` |
| `face-match-url` | Face Match base URL as Keycloak reaches it, on the internal network, e.g. `http://scanovate-face-match:3000`. | |
| `document-liveness-url` | Document Liveness base URL as Keycloak reaches it, on the internal network, e.g. `http://scanovate-document-liveness:8080`. | |
| `document-liveness-pipelines` | Comma separated checks the photo of the document must pass: `default-sr` (screen replay), `default-pc` (printed copy), `default-ps` (portrait substitution), `default-dm` (digital manipulation). Each must be enabled in the service. | all four |
| `document-liveness-calibration` | `REGULAR`, `SOFT` (fewer genuine documents rejected) or `HARD` (fewer attacks missed). | `REGULAR` |
| `document-liveness-min-probability` | Minimum probability (above 0, up to 1) every check must give the photo. Explicit event values are preserved. | `0.4` |
| `face-match-min-similarity` | JSON keyed by document type, with a `default` key for any other type, of the minimum similarity (0 to 1) of the voter's live face with the portrait OCR read from the document. The service's own threshold (`0.67`) applies if higher. | `{"default": 0.67}` |
| `page-languages` | Comma separated languages that both OCR and Liveness Plus have a locale file for (`locales/default/<language>.json`), e.g. `en,tl`. A voter whose language is listed gets Scanovate's pages in it (`translation_language`); any other voter gets the services' default language. Only list languages both services have: a page asked for a language without a locale file can't start. | none: the services' default language |
| `holding-photo` | `REQUIRED`: after the face check, the voter takes a photo of themselves holding the document, which must match their live face with the same minimum similarity. `NONE`: no such photo. | `REQUIRED` |
| `document-camera` | The camera the document scan starts with on a phone or tablet. `REAR`: the one facing away from the voter, which Scanovate's page opens by itself, for voters scanning with their own phone. `FRONT`: the one facing the voter, for a tablet on a stand. The voter can change it on the page, and the device then keeps that choice. On-premise pages served from the portal's own host only. | `REAR` |
| `video-seconds` | Holding time: seconds the image must stay still before the holding photo is taken. A positive whole number. | `5` |
| `doc-id-type` | Auth note with the document type, used to pick the settings and rules. | `sequent.read-only.id-card-type` |
| `user-status` | Auth note set to `VERIFIED` on success. | `sequent.read-only.id-card-number-validated` |
| `attributes-to-validate` | Validation rules, see [Rules](#rules). | the document hasn't expired |
| `attributes-to-store` | Values to store and show for confirmation, see [Rules](#rules). | first name, last name, date of birth |
| `max-attempts` | Failed verifications allowed before the voter is rejected. | `3` |

Missing or malformed service settings, a non-positive number (including
`video-seconds`), an unknown
`holding-photo` policy, or a document type without an OCR type reject the verification with `scanovateInternalError`
before the capture starts. The sides to scan are up to OCR: its
`scan_config.json` says which sides each OCR type needs (a passport only has
its data page).

The settings of our earlier capture page, `ocr-url` (Keycloak no longer calls
OCR), `capture-sides` and `max-image-bytes`, are ignored, and
no realm template writes them any more. A realm or an Election Architect
profile that still has them keeps working.

Realms configured for the B-Trust integration keep working once their
services are set, since the old settings (`base-url`, `client-id`,
`client-secret`, `flow-id`, `execution-mode`, `save-option`, `link-params`,
`doc-id`, `face-capture`, `max-retries`, `max-video-bytes`) are ignored too. Their
rules must be rewritten for the OCR results, though: rules on B-Trust's
processes find no value and reject every voter.
`packages/keycloak-extensions/scanovate-authenticator/scripts/configure-realm.sh`
sets the services and removes the old settings, and warns about such rules (see
[End-to-end test](scanovate_on_premise_guide.md#end-to-end-test)).

### Document types

`ocr-types` says how the OCR service reads each document type. The service
has these OCR types:

| OCR type | Reads | Use |
| --- | --- | --- |
| `passport` | Any ICAO passport, from its MRZ | The Philippine passport. |
| `regula` | Any document known to a Regula Document Reader server, which the OCR service forwards the photo to | Not available: we have no Regula server. See below. |
| `israel_id`, `israel_dl`, `israel_passport`, `stay_permit`, `europe_cards` | Israeli and European documents | Not for COMELEC. |

The `passport` type only accepts a scan whose MRZ it can read and whose check
digits are valid (ICAO 9303). A scan it can't read, of another kind of
document or without a valid MRZ, is an unreadable document
(`scanovateDocumentUnreadableError`), which uses up an attempt.

:::warning Other Philippine documents
The OCR service has no native type for the Philippine driver's license, the
PhilSys ID, the IBP ID or the Seafarer's Book: only the `regula` type could
read them, and it needs a Regula Document Reader server on our infrastructure,
with its own license, configured in the OCR service (`regula.url`). Until that
is decided, leave them out of `ocr-types`: choosing them fails with
`scanovateInternalError`.
:::

:::warning Document authenticity
Document Liveness checks that the document is physical: not shown on a screen,
a printed copy, a replaced portrait or an edited image (see
[Scanovate On-Premise Services](scanovate_on_premise_guide.md#document-liveness-1)).
The OCR service itself doesn't check the document's security features: the
`passport` type's `template_matching_valid` and `document_in_frame_valid`
checks are always `true`, so rules on them prove nothing.
:::

### Rules

Both rule settings are JSON objects keyed by document type (the value of the
`doc-id-type` auth note). The `default` key applies to any other document type.

Each rule reads a value from the results of the OCR service with a
[JSON pointer](https://datatracker.ietf.org/doc/html/rfc6901) in
`attributePath`. When `process` is `ocr`, the pointer is relative to the fields
read from the document; when it's `authentications`, to the checks of the
service. Without `process`, the pointer is relative to the whole results:

```json
{
  "ocr": {
    "mrz_type": "TD3",
    "document_type": "P",
    "document_number": "P1234567A",
    "issuing_country_code": "PHL",
    "nationality_code": "PHL",
    "first_name_english": "JUAN",
    "last_name_english": "DELA CRUZ",
    "date_of_birth": "1990-01-15",
    "date_of_expiry": "2031-01-01",
    "gender": "M",
    "personal_number": "",
    "mrz_text": "P<PHLDELA<CRUZ<<JUAN<<<..."
  },
  "authentications": {
    "template_matching_valid": true,
    "document_in_frame_valid": true,
    "expiry_date_valid": true,
    "face_size_valid": true,
    "face_position_valid": true,
    "face_rotation_valid": true
  }
}
```

These are the fields of the `passport` type. The service gives the MRZ dates
as `yyMMdd`; Keycloak converts `date_of_birth` and `date_of_issue` to
`yyyy-MM-dd` in the past, and `date_of_expiry` to `yyyy-MM-dd` in this
century. Keycloak reads the fields of every side in OCR's result (`front`,
`back` or `scan`; a passport has one), the front's first when a field is on
both. The images the service returns are
never kept, except the portrait until the face comparison.

Validation rule types. The expected value goes in the field named after the
type:

| `type` | Passes when |
| --- | --- |
| `equalValue` | The value equals the literal (ignoring case, accents and surrounding spaces). Works with booleans, e.g. `"true"`. |
| `equalAuthnoteAttributeId` | The value equals the given auth note. |
| `minValue` | The value is a number greater than or equal to the given one. |
| `equalDateAuthnoteAttributeId` | The date equals the date in the given auth note. Needs `valueDateFormat` and `sourceDateFormat`. |
| `isBeforeDateValue` | The given date (or `now`) is strictly before the value. Needs `sourceDateFormat`, and `valueDateFormat` unless it's `now`. |

`errorMsg` sets the message key shown when a rule fails
(`scanovateAttributesError` by default). A missing value fails the rule.

Store rules set `UserAttribute` (the auth note to write) and `type`: `text` or
`date`, which needs `sourceDateFormat` and `storeDateFormat`.

Example for a passport:

```json
{
  "philippinePassport": [
    { "type": "equalValue", "equalValue": "PHL", "process": "ocr",
      "attributePath": "/issuing_country_code" },
    { "type": "isBeforeDateValue", "isBeforeDateValue": "now", "process": "ocr",
      "attributePath": "/date_of_expiry", "sourceDateFormat": "yyyy-MM-dd" }
  ]
}
```

### Printed middle name (viz-ocr)

A Philippine passport's machine readable zone has no middle name. The store
rule `{"UserAttribute": "middleName", "process": "viz", "attributePath":
"/middle_name", "type": "text"}` makes Keycloak ask the `viz-ocr` service to
read the printed middle name from the same photo Scanovate read. It asks only
after document liveness and face match pass, and only for document types whose
store rules include this rule. When viz-ocr is enabled but a document type's
store rules lack the rule, Keycloak logs a warning once per realm and document
type, and the middle name typed on the form stays.

| Tier | What the voter sees |
| --- | --- |
| A | The middle name, or "None printed", prefilled. The voter confirms it. |
| B | Prefilled like tier A, with no highlight and no check to tick. The voter confirms it. |
| C | Nothing changes: the middle name typed on the form stays, and the voter confirms it. |

When the voter's typed middle name already agrees with the passport (the same
name ignoring case and accents, or no middle name written as `_`, `-`, `N/A`
or `NA`), Keycloak keeps the typed spelling. The registry voter's middle name
is never overwritten. The auth notes `middleNameOcrTier` (`A`, `B` or `C`),
`middleNameOcrPresent` (`true`, `false` or `unknown`) and `middleNameSource`
(`ocr` or `voter_typed`) record the outcome. Events record the tier, outcome,
calibration distances and timings under `scanovate_viz_*`, and never a name,
number, date or image.

Keycloak environment:

| Variable | Default | Meaning |
| --- | --- | --- |
| `VIZ_OCR_URL` | `http://viz-ocr:5080` | Base URL of the service. |
| `VIZ_OCR_TIMEOUT_MS` | `4000` | Longest wait. After it, tier C applies. |
| `VIZ_OCR_ENABLED` | `true` | `false` skips the call (tier C). |

Any error, timeout or unexpected answer counts as tier C.

viz-ocr environment:

| Variable | Default | Meaning |
| --- | --- | --- |
| `VIZ_OCR_UPSIDE_DOWN` | `search_again` | A passport photographed upside down. `search_again` turns the photo and finds the machine readable zone again, so it reads as well as the photo taken upright. `keep_band` keeps the zone found upside down: about half a second quicker on such photos, with weaker reads. Any other value stops the service at start. |

### Messages

The following message keys are provided in English and Tagalog:
`scanovateInternalError`, `scanovateVerificationFailedError`,
`scanovateDocumentAuthenticationError`, `scanovateDocumentUnreadableError`,
`scanovateAttributesError`, `scanovateScoringError`,
`scanovateMaxRetriesError`, `scanovateCaptureInvalidError` (no longer shown),
`scanovateCaptureTitle`, `scanovateCaptureThemeRequired`,
`scanovateLivenessError`, `scanovateFaceMismatchError` and
`scanovateFaceNotFoundError`. The capture, error and confirmation pages have
their own texts in English and Spanish (`packages/keycloak-ui/src/login/scanovate/messages.ts`).

### COMELEC janitor

The COMELEC realm template (`packages/windmill/external-bin/janitor/templates/COMELEC/keycloak.hbs`)
offers the voter these document types:

| Document type | `sequent.read-only.id-card-type` | Read on premise |
| --- | --- | --- |
| Passport | `philippinePassport` | Yes, its data page (`passport` OCR type) |
| Driver’s License | `driversLicense` | No, see [Document types](#document-types) |
| PhilSys ID | `philSysID` | No |
| Integrated Bar of the Philippines ID | `iBP` | No |
| Seafarer’s Book | `seamanBook` | No |

The passport must have been issued by the Philippines (`PHL`) and must not have
expired. The voter confirms the first and last names, the document number and
the date of birth read from it.

For every document type, the confirmation lists the middle name right after the
first name, as approvals compare it on its own: the one `viz-ocr` read, else
the one typed on the form, and **Empty** when there is none.

Only Filipino citizens can enroll. The document rules alone don't guarantee
it. Eligibility comes from the voter registry: after the identity verification,
`lookup-and-update-user` only accepts the enrollment when the name and date of
birth read from the document match a pre-loaded voter of the election event.
The `country` and `embassy` fields are the post abroad where the Filipino voter
is registered, not their nationality.

`run.py` fills the template from these `settings` rows of the spreadsheet:

| Setting | Default |
| --- | --- |
| `keycloak_scanovate_liveness_url` | empty |
| `keycloak_scanovate_liveness_secret` | empty |
| `keycloak_scanovate_face_match_url` | empty |
| `keycloak_scanovate_document_liveness_url` | empty |
| `keycloak_scanovate_min_biometric_score_<philis_id\|seaman_book\|passport\|driver_license\|ibp>` | `0.67` |

The `min_biometric_score` settings are the minimum Face Match similarity of
each document type (`face-match-min-similarity`), from 0.0 to 1.0. The service
settings have no usable default: until they're set, enrollment fails with
`scanovateInternalError`. The B-Trust settings (`keycloak_scanovate_base_url`,
`keycloak_scanovate_client_id`, `keycloak_scanovate_client_secret`,
`keycloak_scanovate_flow_id`), the Inetum ones (`keycloak_inetum_min_value_*`)
and `keycloak_scanovate_execution_mode` are no longer read.

:::note Login theme
The COMELEC template selects `sequent-ui-voting` as the realm's login theme and
as the login theme of the `voting-portal`, `onsite-voting-portal` and
`voting-portal-kiosk` clients; the account theme stays `sequent.voting-portal`.
`sequent-ui-voting` inherits `sequent.voting-portal`, so every page not
ported to React looks as before. Import these realms
only into a Keycloak image that ships the React themes: on an older image,
Keycloak falls back to its built-in theme for the whole realm.
:::

### After the identity verification

Once the voter confirms the details from their ID, the registration flow of
the COMELEC template looks them up in the census (`lookup-and-update-user`),
by the names and date of birth read from the document, which the Scanovate
step stores in place of what the voter typed. The step's
`no-matching-voter-policy` decides what an enrollment that matches no voter
becomes:

| Value | Enrollment that matches no voter of the census |
| --- | --- |
| `REJECT` (default) | Rejected automatically (`no-matching-voter`). |
| `PENDING_APPROVAL` | Pending in the election event's **Approvals**, with the same reason, for an election manager to review. The voter sees that their enrollment needs a manual verification. |

The COMELEC template and the sample election event use `REJECT`: COMELEC's
validation matrix (Annex B) disapproves such an applicant automatically, with
notice, and keeps manual review for applicants the system can't validate.
Approving a pending enrollment links it to a voter of the census, so a voter
missing from it is added to the census first.

### Several codes in a row

The COMELEC registration flow asks for a code by email if the voter gave an
email, by SMS if they gave a mobile number, and then for one more to the
same contact details: an email-only voter gets two codes by email. So that
the second doesn't look like the first one failed, the code steps of the
template set `code-progress-policy` to `SHOW` (default `NONE`): with more than
one code, the page shows *Code 1 of 2* and a progress bar, says that another
code follows, and on the last one that the previous code was accepted. The
count comes from the flow: each code step that runs for this voter, the
conditional subflows evaluated with their own conditions. If a condition can't
be evaluated, the page shows no count rather than a wrong one.

## Testing

### Unit tests

The authenticator has unit tests for the OCR results and the MRZ dates, the
rules engine, the Face Match client (request shapes, retries and backoff), the
one-time tokens and callbacks of OCR and Liveness Plus, the realm resource and
the authentication flow (capture pages, results, face comparison, document
reading, confirmation, attempts and configuration errors):

```bash
cd packages/keycloak-extensions
mvn -B -pl scanovate-authenticator -am verify
```

The capture page has unit and Storybook interaction tests of its steps and of
the messages of the embedded pages:

```bash
cd packages/keycloak-ui
yarn test
```

### Sample election event

`packages/step-cli/data/scanovate-enrollment/` has an election event that
enrolls voters with the Scanovate services of the dev container:

| File | Contents |
| --- | --- |
| `election-event.json` | The *Scanovate Enrollment Demo* election event: one area (`Japan - Tokyo PE`), one election and one contest. Its Keycloak realm is the COMELEC realm template with enrollment enabled, the `sequent-ui-voting` login theme, and `scanovate-registration` pointing to the services of the dev container (`https://localhost:8443/biometric` and `http://scanovate-face-match:3000`). Like the template, it reads passports with the `passport` OCR type (`ocr-types`). |
| `voters.csv` | The voter registry: `JUAN DELA CRUZ`, born `1990-01-01`, registered at the Tokyo PE. |

The data read from the document must match a voter of the registry, so to
enroll with your own passport, import a voters CSV with your data instead. The
[End-to-end test](scanovate_on_premise_guide.md#end-to-end-test) goes through
the whole enrollment step by step.

The development election event realm also ships a `scanovate-registration`
config pointing to the same services, to be added to its registration flow
from the Keycloak admin console (http://127.0.0.1:8090).

### Load tests

Every enrollment needs a camera, a live person and a document, so load tests
can't enroll voters through the identity verification. Load test their
enrollment without the `scanovate-authenticator` step, and size the Scanovate
services with their own figures (see
[Running them in the development environment](scanovate_on_premise_guide.md#running-them-in-the-development-environment)).

### Testing without your own documents

Real voters' documents must never be used for testing, and avoid using
personal documents in shared environments:

- Printed official specimen images published by issuing agencies are useful
  to check that the OCR fields resolve. The
  face match fails with them because the holder isn't you: use a separate test
  authenticator config with a lower `face-match-min-similarity`, and never use
  it in production.
- A synthetic passport data page with a valid MRZ, printed in the OCR-B
  typeface (e.g. the free `ocrb10.otf` of the CTAN `ocr-b-outline` package),
  is read by the `passport` OCR type. Check digits must be valid, and MRZ text
  in other typefaces is misread.

## Carrying a configuration through Excel

Election Architect preserves the Scanovate settings supplied in an election
export, including the real `liveness-secret`. First export the source event with
**integration secrets included**, using an authorized account and an encrypted
export. Architect does not connect to Keycloak to retrieve or recover a secret.
A source containing an asterisk mask is refused. Re-export it with the real
credential rather than treating a mask as a usable value.

The Excel **Parameters** sheet carries `keycloak_event_realm` as a complete JSON
realm, including all authenticator settings and unknown future fields. The
`keycloak_event_realm_source_event_id` row records the original event identifier
so platform URLs can be rebuilt even if the source realm has a custom name.
Long realm values use adjacent `value+` continuation columns. Keep these columns
in order: together they form one value. This also preserves strings such as
leading-zero credentials, whitespace, UUIDs and JSON-looking values exactly.

A supplied whole-realm parameter takes precedence over the plan's base realm.
An explicitly selected authentication preset still applies its configured
behavior. To override preset settings, use the existing
`keycloak_event_realm.authenticatorConfig` parameter with the desired alias and
settings JSON. Inputs containing masked credentials are rejected before workbook
export or build, including standalone configuration patches; start from a valid
unmasked source rather than using another row to repair a masked source.
Scanovate must have its own authenticator configuration, not one shared with
another provider. Its settings are kept byte-for-byte when structural platform
identifiers are rewritten during build and import.

Keycloak's export hides, as `**********`, the secret and also **every setting
the exporting server's authenticator doesn't declare**: one a newer version
added (`page-languages` on a server that predates it) or one an earlier
version read and a later one dropped (`ocr-url`, `capture-sides`,
`max-image-bytes`). Such a setting had no effect on the exporting server, and
its value isn't in the file. An import leaves these settings out, so the
importing server's defaults apply, and warns with the configuration's alias
and the settings' names (*Scanovate settings left out*); installed as text
they would stop the authenticator (*Scanovate configuration invalid:
component=capture*, for a masked `page-languages`). A masked `liveness-secret`
is still refused. An event imported on another installation still needs that
installation's own `liveness-url` and `liveness-secret`: the file carries the
exporting server's.

**The workbook, saved plan and derived import files contain credentials.** The
whole realm can also contain other credentials already present in the source;
no other credentials are fetched or unmasked. Protect all of these files with
encryption in storage and transit and restrict them to authorized administrators.
A generated `.xlsx` is not automatically password-encrypted. Do not attach these
files to tickets, commit them, or include their contents in logs.
