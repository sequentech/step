-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- The public "Locate your ballot" check reads the ballot box by exact Ballot
-- ID, without a voter. No other index covers ballot_id.
-- A hash index is enough: the check never matches a prefix or a range, and a
-- Ballot ID is a SHA-256, so one lookup reaches one row and the election is
-- checked on that row. It stores a 4-byte hash per row instead of the 64
-- characters, which keeps it about a quarter the size of a B-tree on
-- (election_event_id, election_id, ballot_id) and cheaper to update on a cast.
-- Building it locks the table against writes, so apply this migration while
-- no election is open.
CREATE INDEX IF NOT EXISTS idx_cast_vote_ballot_id
    ON sequent_backend.cast_vote USING hash (ballot_id);
