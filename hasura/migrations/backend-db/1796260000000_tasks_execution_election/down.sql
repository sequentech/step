-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Every admin of the tenant sees every task again.
DROP INDEX IF EXISTS sequent_backend.tasks_execution_election_idx;
ALTER TABLE sequent_backend.tasks_execution DROP COLUMN election_id;
