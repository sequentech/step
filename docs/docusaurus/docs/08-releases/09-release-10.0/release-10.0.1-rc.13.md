---
id: release-10.0.1-rc.13
title: Release 10.0.1-rc.13
---
<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Release 10.0.1-rc.13

This is a release candidate, not the final 10.0.1 release. Compared with [v10.0.0](./release-10.0.0.md), it adds an offline ballot-to-tally audit and fixes election-scoped voter lists, tally calculations and electoral-log delivery. The last change since rc.12 makes the election dashboard, voter list, export, bulk selection and participation report use the election's actual authorization key rather than its display alias or just its areas. [Latest voter-scope fix](https://github.com/sequentech/step/pull/4259) · [Full stable-to-RC comparison](https://github.com/sequentech/step/compare/v10.0.0...v10.0.1-rc.13).

## Ballot audit and electoral logs

- **Verify an entire tally offline.** Auditors can compare accepted signed cast-vote records and receipts against the encrypted ballots selected for mixing, using restored backups and the authority's trusted keys. The report distinguishes a verified result from missing evidence. Per-election ceremony boards and ImmuDB hot backups are supported. [Audit workflow](https://github.com/sequentech/step/pull/3968), [ceremony boards](https://github.com/sequentech/step/pull/4085), [backup formats](https://github.com/sequentech/step/pull/4087).
- **Keep evidence of excluded ballots.** Newly extracted tallies retain private snapshots of auditable excluded ballots with their exclusion reasons; the ballots stay out of the mix. Old tally sessions do not gain snapshots retroactively. [Extraction and archives](https://github.com/sequentech/step/pull/3314).
- **Keep accepted votes and their logs together.** An accepted vote and its signed electoral-log record are stored in the same database transaction. If delivery is interrupted, the record can be retried without casting the vote again or writing the same event twice. [Transactional outbox](https://github.com/sequentech/step/pull/4104), [delivery acknowledgements](https://github.com/sequentech/step/pull/3637).

## Voters, turnout and tallying

- Election results count each enabled, eligible voter once, including voters in areas with only acclaimed contests. This fixes the turnout denominator for new tallies without rewriting stored results. Voter lists and counts also perform better on large events. [Tally census](https://github.com/sequentech/step/pull/3927), [voter-list performance](https://github.com/sequentech/step/pull/3323).
- Weighted instant-runoff tallies now use the **weight** of active ballots, not their number, for round majorities and percentages. When every ballot has weight one, the calculation is unchanged. [Weighted IRV](https://github.com/sequentech/step/pull/3636).
- Cast contests must match the ballot style. Additional checks cover signed ceremony messages, shuffle proofs and decryption factors; undecodable plaintexts count as invalid ballots. A cyclic area tree stops the tally instead of omitting areas. [Ballot checks](https://github.com/sequentech/step/pull/3613), [ceremony verification](https://github.com/sequentech/step/pull/3567), [invalid ballots](https://github.com/sequentech/step/pull/3672), [area validation](https://github.com/sequentech/step/pull/3586).

## Voting, administration and reports

- Explicitly choosing a blank vote no longer produces an undervote warning. Keyboard focus and mobile accessibility were improved, and a ballot-locator link opened in kiosk mode stays in kiosk mode. [Explicit blank](https://github.com/sequentech/step/pull/4232), [accessibility](https://github.com/sequentech/step/pull/3400), [kiosk links](https://github.com/sequentech/step/pull/3356).
- Voters who share login attributes can sign in concurrently, while failed PIN attempts are limited. Ballot-locator entries show username and message details only to the voter they belong to. [Concurrent logins](https://github.com/sequentech/step/pull/3310), [PIN protection](https://github.com/sequentech/step/pull/3575), [log privacy](https://github.com/sequentech/step/pull/3598).
- New events inherit the tenant's voting channels unless explicitly configured. Per-voter letters and manual-verification reports can use voter fields and formatting helpers; secret fields still require permission. [Channel defaults](https://github.com/sequentech/step/pull/3462), [report templates](https://github.com/sequentech/step/pull/3518).
- Generated reports are private by default, Chromium PDF rendering no longer hangs at startup, and service logs omit sensitive credentials and voter data. Operators can set Rust logging per module. [Report access](https://github.com/sequentech/step/pull/3556), [PDF rendering](https://github.com/sequentech/step/pull/3918), [log privacy](https://github.com/sequentech/step/pull/3653), [module logging](https://github.com/sequentech/step/pull/4320).

## Access and service updates

Tenant, event and permission-label checks now apply more consistently to imports and changes to election data. Deferred registration requires a single exact match, and importing an event realm no longer carries over inherited user credentials. The Keycloak base image moves to 26.7.5, with an additional JDK security mitigation in the supplied images. [Tenant scoping](https://github.com/sequentech/step/pull/3614), [deferred registration](https://github.com/sequentech/step/pull/3570), [realm import](https://github.com/sequentech/step/pull/3562), [Keycloak update](https://github.com/sequentech/step/pull/3577), [JDK mitigation](https://github.com/sequentech/step/pull/4285).

## Before upgrading

1. Apply the bundled Hasura migrations and metadata, including the new electoral-log outbox, before starting the upgraded services. Keep the electoral-log dispatcher and its periodic relay running so interrupted deliveries are retried. Election state and results should be written through the supported actions. [Outbox migration and relay](https://github.com/sequentech/step/pull/4104), [election-state safeguards](https://github.com/sequentech/step/pull/3573).
2. Check Harvest's trusted sign-in addresses and set `KIOSK_KEYCLOAK_URL` on **every** environment. Move scripts that use a browser client for password login to the confidential `cli-account-admin` client before migrating existing realms; new client defaults do not automatically change existing realms. [Issuer configuration](https://github.com/sequentech/step/pull/4143), [client migration](https://github.com/sequentech/step/pull/4222).
3. Use generated trustee keys outside local development. Check external assets in custom PDF templates against the renderer's permitted sources, and confirm scoped admins can still access their own events and reports. [Trustee keys](https://github.com/sequentech/step/pull/3579), [PDF resources](https://github.com/sequentech/step/pull/3674), [permission labels](https://github.com/sequentech/step/pull/3592).
4. If you run the supplied MinIO-compatible storage, back up existing data before switching to the pinned Silo server and client images. Service names, volumes and ports are unchanged. [Storage change](https://github.com/sequentech/step/pull/3388).
