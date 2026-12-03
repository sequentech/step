-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- The public "Locate your ballot" check reads one election's ballot box by
-- exact Ballot ID, without a voter. No other index covers ballot_id.
-- Building it locks the table against writes, so apply this migration while
-- no election is open.
CREATE INDEX IF NOT EXISTS idx_cast_vote_ballot_id
    ON sequent_backend.cast_vote (election_event_id, election_id, ballot_id);
