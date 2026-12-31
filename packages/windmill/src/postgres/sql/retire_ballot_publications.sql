-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Publications replaced by publishing $1. $4 is its election, or null when it
-- covers the whole event; it limits the scope of what is already published.
-- A waiting publication is replaced only if it is older and shares an election:
-- publishing it later would bring back older ballots. Newer ones stay waiting.
UPDATE sequent_backend.ballot_publication AS other
SET deleted_at = NOW()
FROM sequent_backend.ballot_publication AS chosen
WHERE chosen.id = $1
  AND chosen.election_event_id = $2
  AND chosen.tenant_id = $3
  AND other.id <> chosen.id
  AND other.election_event_id = chosen.election_event_id
  AND other.tenant_id = chosen.tenant_id
  AND other.deleted_at IS NULL
  AND CASE
      WHEN other.published_at IS NOT NULL
          OR COALESCE(cardinality(other.election_ids), 0) = 0
          OR COALESCE(cardinality(chosen.election_ids), 0) = 0
          THEN ($4::uuid IS NULL OR other.election_id = $4)
      ELSE other.election_ids && chosen.election_ids
  END
  AND (other.published_at IS NOT NULL OR other.created_at < chosen.created_at)
RETURNING other.id;
