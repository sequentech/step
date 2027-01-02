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

The electoral log can't be edited or erased, so every entry follows the same rules.

## Rules

1. **Only after the change succeeds**, never before: an entry for a change that then failed would
   stay as a false record.
2. **A change in our database:** the entry goes into an outbox in the change's own transaction, so
   both are saved or neither is.
3. **A change elsewhere** (Keycloak, VoterView, S3): the entry goes into an outbox right after the
   change succeeds, in a transaction of its own.
   For a change saved in both, the entry goes into our transaction, which commits last. If that
   fails, the entry of the other half is recorded on its own (`apply_reconciliation_patch`).
4. **Nobody waits for the electoral log.** An outbox worker posts the entry in the background and
   keeps it while the log or its signer is down.
5. **A failed entry doesn't leave the change half-done.** If the entry can't be stored after the
   change, the steps the change still owes run anyway, and the request or task then fails saying the
   change was made without its entry. Bulk tasks list it with their other failures and go on.
   A refused vote and a Datafix request are the exceptions: if the entry can't be stored, that is
   logged, and the voter still gets the refusal and Datafix its answer.
6. **Exception: secrets.** Showing or writing a secret attribute is logged before it happens, and
   refused if the entry fails.

## Which outbox

| What is recorded | How its entry is written | Details |
| --- | --- | --- |
| An action on an election event: voting status, ceremonies, tally, publications, reports, imports, reconciliation, password changes, readiness | `ActionLog` in the action's transaction; right after the change, in a transaction of its own, when the change is only in Keycloak (a password) | [Below](#recording-an-action) |
| An administrator's change to a setting or another row, by Harvest or Windmill | `audit_log::stage` in the change's transaction, or `audit::act_for` on that transaction so the `audit_change` trigger writes it; `kick_audit_log_outbox()` after the commit | [Tenant log](04-electoral-log-tenant-log.md), sections 4, 6 and 6.1 |
| A change made in Keycloak | `audit::record` right after the call, in a transaction of its own; a failure answers `The change was made, but its audit entry could not be queued` | [Tenant log](04-electoral-log-tenant-log.md), section 6 |
| A task's change, import or export | `task_audit::record` after the change, one entry per task (`task_audit::bulk` for many rows). A reconciliation writes one entry per voter it applies (`task_audit::commit`) | [Tenant log](04-electoral-log-tenant-log.md), section 6 |
| The import or deletion of a certificate authority | `electoral_log_outbox::write_outbox_entry` in the action's transaction, under `lock_scope` | [Task queues](../03-development-environment/task-queues-pgmq.md), "Electoral-log entries waiting for their signer" |
| Something that failed, so it has no transaction to share (a ballot publication, an enrollment window's problems) | `PendingStatement::queue` | `services/electoral_log_pending.rs` |
| A refused vote, a Datafix request | Signed and sent to the event queue; if that fails, the outbox | [Below](#what-a-voter-waits-for) |
| An accepted ballot | The ballot box's sequencer | [Ballot box](03-electoral-log-ballot-box.md) |
| A change a person makes through Hasura | The `audit_change` trigger, in the change's transaction; a new table that people can write needs it | [Tenant log](04-electoral-log-tenant-log.md), sections 5 and 5.2 |
| A step of signing a protected action | `signing::log::stage` in the step's transaction; `kick_signing_log_outbox()` after the commit | [Design](01-electoral-log-design.md), section 6.1 |

The audit-log outbox posts each log's entries in order, retries a failed one with a backoff of up to
10 minutes for as long as it takes, and alerts from the fifth failed attempt
([Tenant log](04-electoral-log-tenant-log.md), section 4.3).

## Recording an action

```rust
let log =
    ActionLog::for_admin_user(&tx, tenant_id, event_id, user_id, username.clone(), None, None)
        .await?;
log.tally_open(election_ids, Some(user_id.to_string()), username).await?;
tx.commit().await?;
kick_audit_log_outbox();
```

- **Who signs.** `for_admin_user` signs the entry now, with the administrator's key, which it makes
  the first time. `for_the_system` is for what a task does by itself. The batch task adds the log's
  own signature when it stores the entry, so an action goes on while the log's signer is down. Only
  the first action of each administrator needs a signer, the tenant log's: it signs the announcement
  of their key, which is then kept in the vault.
- **Record last**, after the change and all its row locks are taken. The entry takes the log's lock
  until the transaction ends: whoever holds it and then waits for a row that another action holds
  can block both for good. For the same reason, send e-mails and upload files before, not after.
- **One transaction, one connection.** After recording, don't write to the same log on another
  connection before the commit (`PendingStatement::queue`, a direct post): it would wait for your
  own transaction, and fail.
- **Once-only entries** (a report's manifest, a package import, a matrix version) carry a name of
  their own, so a repeated task records them once.
- **A new kind of entry** needs a method in `ActionLog` and its statement in `is_action_statement`
  (`services/electoral_log_pending.rs`), or it is refused when it is recorded.

An entry is stored a few seconds after the commit. Until then the log takes no direct writes, so
that it keeps its order: accepted ballots wait in their ballot box, and a direct write waits up to 15
seconds before it is refused. A checkpoint published because voting opened or closed, or a tally
ended, waits up to 30 seconds, so that it covers the entries recorded before it.

## What a voter waits for

A voter's request must not take the log's lock, which every vote would then queue for. So a refused
vote's entry and a Datafix request's entry are signed and sent to the event queue. If they can't be
(the signer or the task queue is down), they go to the outbox under the same delivery ID, which
stores them once.

## Direct writes

These writes don't go through an outbox, and only these may:

- secret attributes, as rule 6 asks;
- a checkpoint's record and the record that continues an imported log, which describe the log itself;
- an administrator's key announcement;
- the outcome of a message to a voter, which the message ledger keeps and posts until it is stored;
- the answer to a request ("Tenant activity"), which exists only once it is sent;
- seals, and the entries of an exported log when its election event is imported.

Don't send an entry to the event queue yourself either (`enqueue_electoral_log_event`): the sender
waits for the task queue, and the entry is lost if sending it fails. A refused vote does it because
[a voter can't wait for the log's lock](#what-a-voter-waits-for), and goes to the outbox when it fails.

The `electoral_log_append_coverage` tests list all these writes with the reason for each, and fail on
any other.

## One entry per change

A change has one entry, written after it. If the process stops between a change made outside the
database and its entry, the change is left without one. Don't add an "about to" entry before a
change to cover this.
