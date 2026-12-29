-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SELECT id, ballot_eml IS NOT NULL AS has_eml, deleted_at IS NOT NULL AS deleted
FROM sequent_backend.ballot_style
WHERE tenant_id = $1 AND election_event_id = $2 AND ballot_publication_id = $3
  AND ($4::uuid IS NULL OR election_id = $4)
ORDER BY election_id, area_id, id;
