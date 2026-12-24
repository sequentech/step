-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The latest publication created after $1 that was already published and that
-- publishing $1 would undo:
-- * One with any of the same elections, even if it was replaced since, because
--   voters would get older ballots back.
-- * If $1 is for the whole event, any that is still live. Publishing $1 retires
--   it, which could leave its elections without ballots.
-- Without a list of elections, a publication covers its own election or, if it
-- has none, the whole event (null).
WITH publication AS (
    SELECT id, election_id, created_at, published_at, deleted_at,
        CASE
            WHEN cardinality(election_ids) > 0 THEN election_ids
            WHEN election_id IS NOT NULL THEN ARRAY[election_id]
        END AS elections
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
      chosen.elections IS NULL
      OR newer.elections IS NULL
      OR newer.elections && chosen.elections
      OR (chosen.election_id IS NULL AND newer.deleted_at IS NULL)
  )
ORDER BY newer.created_at DESC
LIMIT 1;
