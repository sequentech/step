---
id: monitoring_data_sources
title: Monitoring Data Sources and Presets
sidebar_label: Data sources and presets
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

A monitoring data source is a set of governed facts with a fixed counting
unit. Configuration can only pick a source, one of its templates and the
template's parameters, so changing what a source counts, or adding a source,
is a code change reviewed like one. The
[configuration reference](../../02-election_managers/02-reference/12-monitoring-configuration.md#data-sources)
lists the sources as administrators see them; the
[architecture](./01-monitoring-architecture.md) page describes the snapshot
job that runs the producers.

## How a source is declared

`DataSourceId::spec()` in `packages/sequent-core/src/monitoring/sources.rs`
is the only place a source's contract is stated:

| Field | Meaning |
|---|---|
| `counting_unit` | What one unit of its figures is (`DISTINCT_VOTERS`, `POSTS_IN_SCOPE`, `ATTEMPTS`, …). The portal translates it into the help under the data source. |
| `measures` | The numbers it reports. A query may ask only for these. |
| `templates` | The result shapes it offers (`summary`, `by_group`, `by_post`, `timeseries`, `by_measure`). |
| `builtin_dimensions` | Which of `region`, `post`, `country`, `reason`, `state`, `category` it can group by. `region`, `post` and `country` are also the dashboard selectors that can narrow it. |
| `voter_dimensions` | `CONFIGURED` when its rows carry the voter dimensions the event's settings declare, else `NOT_APPLICABLE`. |
| `states` | For a source that counts Posts, the states a Post moves through; `PostState::has_reached` defines each milestone. |
| `producer` | `Available`; `Interim(InterimRule)`, counted by a stand-in until the producer it names exists; or `Pending(PendingProducer)` naming what is missing. |

A `Pending` source is declared so presets can place its widgets before its
producer exists. The snapshot job records it as `NOT_CONNECTED` with its
reason, and its widgets show "Not connected · reason" and never a zero. No
source is pending now: each is counted by its producer or by an
[interim rule](#interim-sources). The `PendingProducer` variants stay, as
the producers the interim rules stand in for.

## Test voting and final testing

Both are counted from what the platform already records:

- **`test_voting`.** An ERT test twin is an election whose annotations carry
  `test_copy_of`, the external id of the election it copies.
  `sequent_core::election_config::companion::is_test_election` is the one
  reading of that marker. `load_facts` resolves each twin to the Post it
  copies (`Post::test_copy_of`; a twin whose original is not in the event
  stays its own Post). A voter's rows in a twin carry their test ballot in
  `first_voted_at`, as the projection reads it from the twin's ballot box, so
  no column is written for it. `produce` places those rows at the copied
  Post and counts them only for `test_voting`: `test_voted` is a
  pre-enrolled voter with a test ballot, in the hour of their first one. The
  other voter sources count official rows only, so a test ballot is never a
  vote in `voter_turnout` or `voting_enrollment_activity`.
- **`final_testing_lockdown`.** A Post is `TESTED` once its
  `status.lifecycle_windows.FINAL_TESTING` is `CLOSED` (the scheduler's
  `END_FINAL_TESTING`), and `LOCKED_DOWN` once tested while the event's
  `presentation.locked_down` is `locked-down`. The readiness check's signed
  pass compares two whole events, never one Post, so it is not what makes a
  Post tested. The event's lockdown is one of the inputs a pass digests
  (`CountedInputs::event`), so locking down counts again.

## Attack detections and helpdesk

Both are counted by [interim rules](#interim-sources) until the systems
that own them are connected:

- **`attack_detections`.** `DETECTIONS_BY_SIGN_IN_RULES` reads the sign-in
  counters that `access_security` reads (`monitoring_login_counter`, per
  quarter hour of UTC), which also keep Keycloak's brute-force lockouts.
  Each detection has a `category` (`DetectionCategory` in `sources.rs`):

  | Category | One detection is |
  |---|---|
  | `brute_force` | Each account lockout Keycloak records (`USER_DISABLED_BY_TEMPORARY_LOCKOUT`, `USER_DISABLED_BY_PERMANENT_LOCKOUT`). The realm's brute-force protection settings decide when an account is locked. |
  | `credential_stuffing` | Each quarter hour in which sign-in failures for usernames that match no account (`login_failures_unregistered` in `access_security`) reach the settings' `detections.credential_stuffing_failures` (default 20). |
  | `otp_abuse` | Each quarter hour in which password reset requests (`SEND_RESET_PASSWORD`: a code or a new password sent by message) reach `detections.otp_abuse_requests` (default 20). |

  `detections` is the sum, and the series puts each detection in the hour
  that holds the start of its quarter hour. Detections belong to the whole
  event: they have no region, Post or country. An election set narrower
  than the event's counts them from the attempts its viewers see in
  `access_security`: attempts naming no account, and accounts whose area
  votes in one of its Posts. The counters keep event types, not Keycloak's
  error codes, so a wrong one-time code and a wrong password look alike;
  both feed Keycloak's lockouts, which `brute_force` counts. The settings
  check refuses a threshold of 0, and changing the `detections` block
  recounts like any settings change. The rule's notice names
  `detections.owner` when the settings give it.
- **`helpdesk`.** `ISSUES_RECORDED_IN_STEP` counts the issues recorded in
  Step, in `sequent_backend.monitoring_helpdesk_issue`. `issues` counts
  every issue in scope and `pending_issues` those not `RESOLVED`, by
  `region`, `post` and `category`; the series places each issue in the hour
  of its `reported_at`. An issue counts at the event, at its Post, and at
  its region, or else at its Post's regions. One with no Post, or whose
  Post is no longer in the event, counts at the event scope only, and only
  in the event's full election set, so a viewer limited to some Posts does
  not see it.

An issue's row holds, besides its `id`, `created_at` and `updated_at`:

| Column | Holds |
|---|---|
| `tenant_id`, `election_event_id` | Its event. Deleting the event deletes its issues. |
| `election_id` | Its Post, optional. It has no foreign key, so an issue keeps its Post when the election leaves the event. |
| `region` | Optional, up to 200 characters. Empty means the Post's regions. |
| `category` | Free text, up to 100 characters. |
| `status` | `OPEN` (the default), `IN_PROGRESS` or `RESOLVED`. |
| `reported_at` | When the issue was reported; when it was recorded, unless given. |
| `resolved_at` | Set exactly when the status is `RESOLVED`, and not before `reported_at`. |
| `external_id` | Its reference in a helpdesk system, optional, up to 200 characters, unique within the event. |

The table refuses `TRUNCATE`, and its `audit_change` trigger writes each
change to the audit log. Like the other monitoring tables, it is not tracked
in Hasura's database metadata: Harvest is the way in.

| Route | Hasura action | What it does |
|---|---|---|
| `/monitoring/helpdesk/list-issues` | `monitoringListHelpdeskIssues` | Lists the event's issues, newest reported first: `limit` of them (20 by default, at most 200) from `offset`, with the `total` the filter keeps. `status` keeps `OPEN`, `IN_PROGRESS`, `RESOLVED` or `PENDING` (not resolved) issues; `election_id` keeps one Post's, as on an election's own Dashboard tab. |
| `/monitoring/helpdesk/record-issues` | `monitoringRecordHelpdeskIssues` | Records 1 to 500 issues in one transaction. Each takes a `category`, and optionally `external_id`, `post_id`, `region`, `status` (`OPEN` when absent), `reported_at` (now when absent; not in the future) and `resolved_at` (only for a resolved issue; now when absent). An entry whose `external_id` the event already has updates that issue instead, keeping its `reported_at` unless the entry gives one: that is how an external helpdesk pushes its tickets. |
| `/monitoring/helpdesk/set-issue-status` | `monitoringSetHelpdeskIssueStatus` | Moves one issue to another status. Resolving sets `resolved_at` to now, and any other status clears it. |

All three need `monitoring-helpdesk-write`. A viewer limited to some Posts
lists and changes only those Posts' issues, and only a viewer who sees every
Post lists, records or changes an issue of no Post. Each change is written
to the event's audit log as the administrator's. **Helpdesk issues** in the
Admin Portal's dashboard header uses these routes. The figures follow on the
next snapshot pass.

## Interim sources

An `Interim` source is counted by a stand-in rule for a producer another
team owns, so the dashboards answer their record now and the owner can
replace the rule without touching what reads the facts. Every payload of
the source carries the rule's notice, which the widget shows.

| Source | `InterimRule` | Stands in for | How it counts |
|---|---|---|---|
| `voting_credentials` | `CREDENTIALS_AT_PASSWORD_SET` | `CREDENTIAL_ISSUED_EVENT` (DEV-ENROLLMENT) | `monitoring_voter.credentials_at` is the voter's Keycloak `password` credential time, kept at the earliest seen (`CREDENTIALS_AT_PASSWORD_SET` in `projection.rs`). The message-OTP credential registration creates does not count. COMELEC sets the password at registration for matched voters and at manual approval from the application's credentials. Approved voters: latest application accepted, or imported without one. |
| `attack_detections` | `DETECTIONS_BY_SIGN_IN_RULES` | `ATTACK_DETECTION_FEED` | Lockouts, and quarter hours past the settings' thresholds, from the sign-in counters; see [above](#attack-detections-and-helpdesk). |
| `helpdesk` | `ISSUES_RECORDED_IN_STEP` | `HELPDESK_INTEGRATION` | The rows of `monitoring_helpdesk_issue`, recorded through Harvest; see [above](#attack-detections-and-helpdesk). |

Their notices are `CREDENTIALS_ISSUED_WHEN_PASSWORD_SET`,
`DETECTIONS_BY_SIGN_IN_RULES` and `ISSUES_RECORDED_IN_STEP`.

To replace `CREDENTIALS_AT_PASSWORD_SET` with the credential-issued event:

1. Write `monitoring_voter.credentials_at` from the event instead of the
   Keycloak expression in `projection.rs` (keep the earliest time).
2. Make `voting_credentials` `Producer::Available` in `sources.rs`, and
   remove the rule if nothing else uses it. The notice goes with it.
3. The counting in `producers.rs`, the presets and the widgets stay as they
   are.

To replace `DETECTIONS_BY_SIGN_IN_RULES` with an attack detection feed:

1. Store the feed's detections, each with its time and a
   `DetectionCategory` (a new kind of attack is a new variant, with its
   label), and count them in `producers.rs` instead of the sign-in rules:
   the same `detections` measure, `category` dimension and hourly series.
2. Make `attack_detections` `Producer::Available` in `sources.rs`, and
   remove the rule. The notice goes with it.
3. Stored settings may still hold a `detections` block, and settings refuse
   fields they do not define, so keep the field even when nothing reads it.
4. The presets and the widgets stay as they are.

To replace `ISSUES_RECORDED_IN_STEP` with a helpdesk system:

1. Have the system push its tickets to `monitoringRecordHelpdeskIssues`,
   each with its own reference as `external_id` and its report time as
   `reported_at`, and again whenever a ticket changes: an entry whose
   `external_id` the event already has updates that issue. The caller needs
   `monitoring-helpdesk-write`, and must see every Post to record tickets
   that name no Post.
2. Once the system is the record, make `helpdesk` `Producer::Available` in
   `sources.rs` and remove the rule. The notice goes with it.
3. The table, the counting in `producers.rs`, the presets and the widgets
   stay as they are.

## Connecting a producer

The steps below connect a source's own producer, whether the source is
pending or counted by an interim rule. Write each test first; they should
fail until the step is done.

1. **Record the facts.** Make the owning feature store what the source
   counts, in the backend database. Where the fact is per voter, prefer a
   column of `monitoring_voter`: the projection already has
   `credentials_at` for the credential source. The helpdesk's issues
   already have a table, `monitoring_helpdesk_issue`, which a helpdesk
   system fills through Harvest. Anything new in a table goes
   in a migration, as nullable or
   defaulted columns so the change stays backwards compatible.
2. **Read them in the pass.** Extend `load_facts` in
   `windmill/src/services/monitoring/snapshot.rs` (and the projection, for
   per-voter facts) so the pass reads them inside its REPEATABLE READ
   transaction, into `EventFacts` in `producers.rs`. The pass must read each
   source table once per event, never per viewer.
3. **Produce the payloads.** In `producers.rs`, compute the source's
   `ScopePayload` for every scope and every election set, and return it from
   `produce`:
   - count every scope from its own rows, never by adding up narrower
     scopes, so a voter in two Posts is one voter of their region;
   - count every measure the spec lists at every scope (a missing measure
     reads as "not counted", never as zero);
   - give a share its own numerator measure when the denominator does not
     contain the numerator: `voter_turnout` counts `voted_pre_enrolled`
     (pre-enrolled voters who voted) for "Voted of pre-enrolled", because
     `voted` includes voters who voted without pre-enrolling. The policy
     does not check that a ratio's numerator is within its denominator;
     the preset test `no_turnout_share_passes_100_percent_when_others_vote_too`
     does, for the shipped presets;
   - put missing dimension values under `__unknown__`;
   - for a source with a `timeseries` template, add the measures it puts in
     series to `series_measures`, bucketed by the hour in the event's
     primary time zone;
   - for a Post source, give each Post exactly one state, so the states add
     up to the Posts in scope.
   Test it in `producers_tests.rs` and, against PostgreSQL, in
   `windmill/tests/postgres_monitoring_snapshot.rs`.
4. **Mark it available.** In `sources.rs`, change the source's `producer` to
   `Producer::Available`. Remove its `InterimRule`, if it had one, with the
   rule's notice, and the `PendingProducer` variant the source waited for,
   with their strings in the Admin Portal translations. A run stored before
   still holds a pending source as `NOT_CONNECTED`; `read_scope` reads that
   as not counted for a source that now counts, so the next pass counts it. If
   the source needs a new measure,
   dimension or state, add it as a new variant; the migration's `CHECK`
   lists name every source, so a new source (not a newly connected one)
   needs a migration deployed before the code that writes it.
5. **Keep the samples true.** `sample.rs` builds the made-up payloads used by
   previews, save checks, the preset tests and the renderer tests; make its
   payload for the source match what the producer now writes.
6. **Check the presets.** The widgets for the source already exist in the
   presets; run the sequent-core preset tests, and check the widgets on a
   running stack (see below). Widgets need no change unless the source's
   contract did.

Rolling deploys are safe in both directions: an older Harvest drops a
measure, state or notice it cannot name rather than refusing the payload.
A payload counted before a measure was added still reads: a query that asks
for the new measure is refused as not counted (`NOT_COUNTED`), never shown
as zero, until the next pass that writes the scope counts it.

## Adding a preset

A preset is data, never code. To add one, create
`packages/sequent-core/src/monitoring/presets/<id>/` with:

- `preset.yaml`: `id`, `version` (start at 1), `title`, `description`, and
  optionally `export_requirements` and `owned_elsewhere`;
- `settings.yaml`: where region and country are read, who is
  pre-enrolled, the voter dimensions and, if wanted, the selector words
  and the `detections` block;
- `themes/default.yaml` and any other themes;
- one file per widget under `widgets/` and per dashboard under
  `dashboards/`, each named after its `id`.

The build script lists the directories and compiles the files in, so the
Admin Portal, Harvest and the tests read the same bytes. Record the preset
in `fixtures/preset_versions.txt` by running the sequent-core preset tests
once with `MONITORING_UPDATE_PRESET_VERSIONS=1`. Afterwards, raise `version`
whenever a document changes, and rewrite the file the same way; the tests
fail on a changed preset whose version was not raised. Nothing may
select code by preset or customer id.

## Checking a source end to end

1. Start the backend stack with the renderer (`monitoring-renderer` is in the
   `base` and `full` compose profiles) and an election event with voters.
2. Reset the event to a preset with the `monitoringResetToPreset` action,
   which also switches its Dashboard tab to configured mode.
3. Within one snapshot interval (30 seconds by default) the beat's first pass completes and the
   Dashboard tab shows the figures. Cast votes or decide applications and
   check that the next pass updates them, that ratios and buckets reconcile
   with the totals, and that a label-restricted administrator sees only the
   permitted Posts.
4. Check that the source's widgets are no longer "Not connected", and that
   a source that had an interim rule no longer shows its notice.
