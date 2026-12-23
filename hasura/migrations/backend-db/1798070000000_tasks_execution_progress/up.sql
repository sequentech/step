-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- A nullable column without a default is only a catalog change: no rewrite.
-- It still needs the table to itself for a moment, and tasks queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

ALTER TABLE sequent_backend.tasks_execution
    ADD COLUMN IF NOT EXISTS progress jsonb;

COMMENT ON COLUMN sequent_backend.tasks_execution.progress IS
    'Live progress of the running task: percentage, message, unit, done, total and updated_at. Null if the task does not report it.';
