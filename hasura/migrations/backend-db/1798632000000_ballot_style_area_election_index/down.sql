-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Voters cannot read their ballots while the rollback waits for the table:
-- give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

DROP INDEX IF EXISTS sequent_backend.ballot_style_area_election_idx;
