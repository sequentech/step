-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Vote notifications read when an election was first published for an area,
-- also from the ballot styles of the publications that a later one replaced,
-- which ballot_style_voter_reference_idx does not have. Building it locks the
-- table against writes: no ballot can be published meanwhile, and voters read
-- theirs. Publications also queue behind a migration that waits for the
-- table: give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

CREATE INDEX IF NOT EXISTS ballot_style_area_election_idx
ON sequent_backend.ballot_style (tenant_id, election_event_id, area_id, election_id)
INCLUDE (ballot_publication_id);
