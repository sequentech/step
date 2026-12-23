-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The latest publication created after $1 that was already published for one of
-- its elections, even if it was replaced since. Without a list of elections, a
-- publication covers its own election, or the whole event.
SELECT newer.id
FROM sequent_backend.ballot_publication AS chosen
JOIN sequent_backend.ballot_publication AS newer ON
    newer.election_event_id = chosen.election_event_id AND
    newer.tenant_id = chosen.tenant_id AND
    newer.id <> chosen.id AND
    newer.created_at > chosen.created_at AND
    newer.published_at IS NOT NULL
WHERE chosen.id = $1
  AND chosen.election_event_id = $2
  AND chosen.tenant_id = $3
  AND (
      newer.election_ids && chosen.election_ids
      OR (
          COALESCE(cardinality(newer.election_ids), 0) = 0
          AND (newer.election_id IS NULL OR newer.election_id = ANY(chosen.election_ids))
      )
  )
ORDER BY newer.created_at DESC
LIMIT 1;
