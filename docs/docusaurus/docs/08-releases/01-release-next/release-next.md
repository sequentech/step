---
id: release-next
title: Next release
---
<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->
# Next release

## Election management

### Faster ballot publication for events with many areas

Generating a ballot publication now saves the ballots in batches and uploads several files at a time, without reading each one back. Publishing checks them in small groups instead of loading them all in memory.

### Live progress of long tasks

Generating a ballot publication and importing voters now report what they are doing, how much is done and the percentage. The progress is shown in the task widget, the list of tasks, the task's details and, for publications, the review screen and Publish History. [Tasks](../../02-election_managers/02-reference/02-election-event/10-election_management_election-event_tasks.md).

### Publish a saved ballot publication later

Administrators can leave the review screen while the ballots are generated and publish them later from Publish History. The list shows the status of every publication: generating, not published, published, replaced, failed or not generated.

Publishing a publication replaces the earlier ones that include any of the same elections. An older publication can't be published over a later one that is already published or, if publishing needs signatures, that is waiting for them. [Publish later](../../02-election_managers/02-reference/02-election-event/09-election_management_election-event_publish.md#publish-later).

## Before upgrading

- **Database migration:** `1798070000000_tasks_execution_progress` adds the nullable column `progress` to `sequent_backend.tasks_execution`. It doesn't rewrite the table. It waits up to 5 seconds for the table's lock; if it fails because of that, run it again.
- **Hasura metadata:** apply it after the migration. The admin portal reads the new column.
