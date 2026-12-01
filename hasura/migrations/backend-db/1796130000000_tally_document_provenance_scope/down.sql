-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DROP INDEX IF EXISTS sequent_backend.tally_document_provenance_by_kind;
ALTER TABLE sequent_backend.tally_document_provenance
    DROP CONSTRAINT IF EXISTS tally_document_provenance_kind_is_a_key,
    DROP COLUMN IF EXISTS election_id,
    DROP COLUMN IF EXISTS kind;
