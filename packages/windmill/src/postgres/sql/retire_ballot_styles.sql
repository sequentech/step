-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Ballot styles replaced by publishing $1: every style of the publications $5
-- it retired, and what voters get today for its election $4 (null: the whole
-- event). Publications still waiting to be published keep all their styles.
UPDATE sequent_backend.ballot_style AS style
SET deleted_at = NOW()
WHERE style.ballot_publication_id <> $1
  AND style.election_event_id = $2
  AND style.tenant_id = $3
  AND style.deleted_at IS NULL
  AND (
      style.ballot_publication_id = ANY($5::uuid[])
      OR (
          ($4::uuid IS NULL OR style.election_id = $4)
          AND NOT EXISTS (
              SELECT 1
              FROM sequent_backend.ballot_publication AS waiting
              WHERE waiting.id = style.ballot_publication_id
                AND waiting.election_event_id = style.election_event_id
                AND waiting.tenant_id = style.tenant_id
                AND waiting.published_at IS NULL
                AND waiting.deleted_at IS NULL
          )
      )
  )
RETURNING style.id;
