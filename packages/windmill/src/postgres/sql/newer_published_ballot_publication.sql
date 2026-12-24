-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The latest publication created after $1 that rules out publishing it, because
-- either:
-- - it was already published for one of the same elections, even if it was
--   replaced since: voters would get older ballots;
-- - it is published now and $1 is for the whole event: publishing $1 retires
--   every published publication, and would leave its election without ballots.
-- A publication covers its list of elections. Without one, it covers its own
-- election or, if it has none either, the whole event (null below).
WITH publication AS (
    SELECT
        id,
        election_id,
        created_at,
        published_at,
        deleted_at,
        CASE
            WHEN cardinality(election_ids) > 0 THEN election_ids
            WHEN election_id IS NOT NULL THEN ARRAY[election_id]
        END AS covered_election_ids
    FROM sequent_backend.ballot_publication
    WHERE election_event_id = $2
      AND tenant_id = $3
)
SELECT newer.id
FROM publication AS chosen
JOIN publication AS newer ON
    newer.id <> chosen.id AND
    newer.created_at > chosen.created_at AND
    newer.published_at IS NOT NULL
WHERE chosen.id = $1
  AND (
      chosen.covered_election_ids IS NULL
      OR newer.covered_election_ids IS NULL
      OR chosen.covered_election_ids && newer.covered_election_ids
      OR (chosen.election_id IS NULL AND newer.deleted_at IS NULL)
  )
ORDER BY newer.created_at DESC
LIMIT 1;
