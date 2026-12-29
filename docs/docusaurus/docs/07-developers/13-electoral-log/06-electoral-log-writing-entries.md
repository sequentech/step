---
id: electoral-log-writing-entries
title: Writing an Electoral-Log Entry
sidebar_label: Writing entries
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Writing an electoral-log entry

The electoral log can't be edited or erased, so every entry follows the same rules, on every
release. This page states them and says which ovcs code applies them. Code that does not follow
them yet is tracked in [sequentech/meta#16184](https://github.com/sequentech/meta/issues/16184).

## Rules

1. **Only after the change succeeds**, never before: an entry for a change that then failed would
   stay as a false record.
2. **A change in our database:** the entry goes into an outbox in the change's own transaction, so
   both are saved or neither is.
3. **A change elsewhere** (Keycloak, VoterView, S3): the entry goes into an outbox right after the
   change succeeds, in a transaction of its own.
4. **Nobody waits for the electoral log.** An outbox worker posts the entry in the background and
   keeps it while the log or its signer is down.
5. **A failed entry doesn't leave the change half-done.** If the entry can't be stored after the
   change, the steps the change still owes run anyway, and the request or task then fails saying the
   change was made without its entry. Bulk tasks list it with their other failures and go on.
   A refused vote is the exception: if its entry can't be stored, that is
   logged and the voter still gets the refusal.
6. **Exception: secrets.** Showing or writing a secret attribute is logged before it happens, and
   refused if the entry fails.

## How, on ovcs

| What is recorded | How its entry is written | Details |
| --- | --- | --- |
| An administrator's change in the database, by Harvest or Windmill | `audit_log::stage` in the change's transaction, or `audit::act_for` on that transaction so the `audit_change` trigger writes it; `kick_audit_log_outbox()` after the commit | [Tenant log](04-electoral-log-tenant-log.md), sections 4, 6 and 6.1 |
| A change made in Keycloak | `audit::record` right after the call, in a transaction of its own; a failure answers `The change was made, but its audit entry could not be queued` | [Tenant log](04-electoral-log-tenant-log.md), section 6 |
| A task's change, import or export | `task_audit::record` after the change, one entry per task (`task_audit::bulk` for many rows). A reconciliation writes one entry per voter it applies (`task_audit::commit`) | [Tenant log](04-electoral-log-tenant-log.md), section 6 |
| An entry the administrator must sign (a certificate-authority import or deletion) | `electoral_log_outbox::write_outbox_entry` in the action's transaction, under `lock_scope` | [Task queues](../03-development-environment/task-queues-pgmq.md), "Electoral-log entries waiting for their signer" |
| A best-effort record made while the log's signer is unavailable (a refused ballot, a ballot-publication failure) | `PendingStatement::queue` | `services/electoral_log_pending.rs` |
| An accepted ballot | The ballot box's sequencer | [Ballot box](03-electoral-log-ballot-box.md) |
| A change a person makes through Hasura | The `audit_change` trigger, in the change's transaction; a new table that people can write needs it | [Tenant log](04-electoral-log-tenant-log.md), sections 5 and 5.2 |
| A step of signing a protected action | `signing::log::stage` in the step's transaction; `kick_signing_log_outbox()` after the commit | [Design](01-electoral-log-design.md), section 6.1 |

The audit-log outbox posts each log's entries in order, retries a failed one with a backoff of up to
10 minutes for as long as it takes, and alerts from the fifth failed attempt
([Tenant log](04-electoral-log-tenant-log.md), section 4.3).

## Direct posts

Some actions still append their entry directly and wait for it: opening, pausing, closing and
publishing an election, key ceremonies, tally steps, password changes and others
([Design](01-electoral-log-design.md), sections 6.1 and 6.5). Some of them post before they finish.
They move to an outbox in phase 5 of meta#16184. Don't add new direct posts: write new entries
through one of the ways above. The `electoral_log_append_coverage` test catches a new append path, but not a new direct
post made through the existing helpers (`post_built*`).

Queueing an entry with `enqueue_electoral_log_event`, as a refused ballot does while the signer is
up, is older code too: publishing waits for the task queue, and the entry is lost if it fails
([Design](01-electoral-log-design.md), section 6.1). Don't add new producers.

## Open decision: two entries per change

A change has one entry, written after it. Whether some changes made outside the database should also
get an "about to" entry before them, which would close the gap left when the process stops between
the change and its entry, is an open decision in meta#16184: don't add such entries meanwhile.
