-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- sequentech/meta#15628: the Post (election) a task acts on. A signed
-- action's task is of its signing request's Post, and a released Election
-- Return's task offers that Post's signed results. Hasura shows such a task
-- only to admins whose permission labels reach its Post, as it does the
-- Post itself. NULL: a task of no Post, unchanged (every admin of the
-- tenant sees it). Only the server writes it.
ALTER TABLE sequent_backend.tasks_execution ADD COLUMN election_id uuid;

CREATE INDEX tasks_execution_election_idx
    ON sequent_backend.tasks_execution (tenant_id, election_event_id, election_id)
    WHERE election_id IS NOT NULL;

-- The signed actions' tasks recorded before the column existed.
UPDATE sequent_backend.tasks_execution task
SET election_id = request.election_id
FROM sequent_backend.signing_request request
WHERE task.type = 'RUN_SIGNED_ACTION'
    AND task.election_id IS NULL
    AND request.election_id IS NOT NULL
    AND request.tenant_id = task.tenant_id
    AND request.election_event_id = task.election_event_id
    AND request.id::text = task.annotations ->> 'signing_request_id';
