---
id: release-9.0.5-rc.2
title: Release 9.0.5-rc.2
---
<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Release 9.0.5-rc.2

This is a release candidate, not the final 9.0.5 release. Compared with [v9.0.4](./release-9.0.4.md), it corrects voter counts, fixes voting and trustee workflows, and tightens how election records are accessed and verified. The last change since rc.1 lets operators change the log level of one Rust module without increasing logging across the whole service. [Logging change](https://github.com/sequentech/step/pull/4321) · [Full stable-to-RC comparison](https://github.com/sequentech/step/compare/v9.0.4...v9.0.5-rc.2).

## Voting and ballot verification

- Going forward and then back no longer blocks voters from continuing through the ballot. Decline to Vote and party-list selections now respect the contest's overvote rules. [Back navigation](https://github.com/sequentech/step/pull/2884), [declining to vote](https://github.com/sequentech/step/pull/2893), [list selection](https://github.com/sequentech/step/pull/2643).
- The Ballot Verifier reconstructs the encrypted ballot being audited and uses the Voting Portal's contest order. Receipt links point to the configured portal. [Verification](https://github.com/sequentech/step/pull/3299), [contest order](https://github.com/sequentech/step/pull/2722), [receipt links](https://github.com/sequentech/step/pull/3544).
- Localized alerts, support materials and voting instructions render more reliably. The Keycloak sign-in header is visible on mobile, and OTP prompts have Catalan translations. [Localized alerts](https://github.com/sequentech/step/pull/2595), [support materials](https://github.com/sequentech/step/pull/3032), [mobile header](https://github.com/sequentech/step/pull/3058), [Catalan OTP](https://github.com/sequentech/step/pull/2699).

## Admin Portal, ceremonies and results

- **Eligible voters:** the election dashboard excludes disabled accounts. Tally results count each eligible voter once for the election, even across multiple areas; service accounts are not voters. This can change the turnout denominator. [Election census](https://github.com/sequentech/step/pull/3924), [service accounts](https://github.com/sequentech/step/pull/2985).
- **Trustee prompts:** Next is available only when the trustee can proceed; finished ceremonies no longer offer an unusable next step. Trustees not selected for a tally are not asked for a key, and a duplicate upload is no longer reported as an invalid key. [Key ceremony](https://github.com/sequentech/step/pull/3243), [completion](https://github.com/sequentech/step/pull/3286), [tally participants](https://github.com/sequentech/step/pull/3292), [duplicate uploads](https://github.com/sequentech/step/pull/3291).
- **Imports, logs and reports:** large event imports no longer silently stop, the electoral-log timestamp filter and activity-log exports work again, and Chromium-based PDF generation no longer hangs at startup. [Large imports](https://github.com/sequentech/step/pull/2741), [timestamp filter](https://github.com/sequentech/step/pull/2272), [log export](https://github.com/sequentech/step/pull/3025), [PDF rendering](https://github.com/sequentech/step/pull/3917).
- **Tally validation:** cast contests are checked against the ballot style; trustee messages, shuffles and decryption evidence receive additional checks. Undecodable plaintexts count as invalid ballots, and a cyclic area hierarchy fails the tally instead of silently omitting areas. [Ballot style](https://github.com/sequentech/step/pull/3851), [ceremony verification](https://github.com/sequentech/step/pull/3693), [invalid ballots](https://github.com/sequentech/step/pull/3698), [area validation](https://github.com/sequentech/step/pull/3756).

## Permissions and privacy

Event imports, voter edits, reports, and writes to election state and results now enforce tenant, event, role or permission-label boundaries more consistently. Deferred registration requires one exact voter match. Generated reports are private by default, and services avoid logging credentials, trustee private keys and voter data. [Tenant access](https://github.com/sequentech/step/pull/3781), [permission labels](https://github.com/sequentech/step/pull/3782), [registration](https://github.com/sequentech/step/pull/3710), [private reports](https://github.com/sequentech/step/pull/3555), [application logs](https://github.com/sequentech/step/pull/4027), [trustee logs](https://github.com/sequentech/step/pull/4270).

The supplied Keycloak images pin Keycloak 24.0.5 and mitigate a JDK security issue; this is an image-level mitigation, not a JDK upgrade. Release builds also wait for the required images before triggering deployment. [Keycloak images](https://github.com/sequentech/step/pull/4286), [release builds](https://github.com/sequentech/step/pull/4308).

## Before upgrading

1. Apply the bundled Hasura migrations and metadata. Election-state and results writes now go through the supported service actions; existing elections without explicit channels retain the effective online-only default. [Database and metadata changes](https://github.com/sequentech/step/pull/3713).
2. Check Harvest's trusted sign-in addresses, including `KIOSK_KEYCLOAK_URL` on **every** environment. Harvest can start without that setting but will reject kiosk login tokens. Move CLI scripts using browser clients to the confidential `cli-account-admin` client **before** migrating existing realms; changing the image alone does not harden existing clients. [Issuer configuration](https://github.com/sequentech/step/pull/4142), [client migration](https://github.com/sequentech/step/pull/4223).
3. Use generated trustee keys outside local development. Check custom PDF templates: images and fonts hosted on unrelated sites must move to supported assets or the configured public bucket. [Trustee configuration](https://github.com/sequentech/step/pull/3767), [PDF resource policy](https://github.com/sequentech/step/pull/3679).
4. If you run the supplied MinIO-compatible storage, back up its existing data before switching to the pinned Silo server and client images. The service names, volumes and ports are preserved. [Storage change](https://github.com/sequentech/step/pull/3389).
