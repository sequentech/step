-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SELECT style.id, style.ballot_eml
FROM sequent_backend.ballot_style AS style
JOIN sequent_backend.ballot_publication AS publication ON
    publication.id = style.ballot_publication_id AND
    publication.tenant_id = style.tenant_id AND
    publication.election_event_id = style.election_event_id
WHERE style.tenant_id = $1 AND style.election_event_id = $2
  AND style.election_id = ANY($3)
  AND style.deleted_at IS NULL
  AND publication.is_generated IS TRUE
  AND publication.published_at IS NOT NULL
  AND publication.deleted_at IS NULL
  AND ($4::uuid IS NULL OR style.id > $4)
ORDER BY style.id
LIMIT $5;
