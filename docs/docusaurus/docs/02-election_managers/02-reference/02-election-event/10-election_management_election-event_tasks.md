---
id: election_management_election_event_tasks
title: Tasks
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


Monitor the execution of previous tasks and access detailed information about system actions. This feature provides insights into task progress, system behavior, and operational history, ensuring transparency and traceability.

### Progress

While a task runs, the **Progress** column shows how much of it is done and what
it is doing, for example "47% · Uploading ballot files · 38,400 of 154,000". It
is updated by itself.

- A bar that moves without a percentage means that the total isn't known.
- A dash means that this kind of task doesn't report its progress.
- An amber bar means that nothing new was reported for at least 2 minutes. The task may still finish.
- A failed task keeps the progress it had when it failed.

Generating a ballot publication and importing voters report their progress.

### View a Task

- Select the **eye icon** in the Actions column.
- View detailed information about this specific task.
- Select **Back** to return to the table view.
