-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Internal server registry, still not tracked by Hasura metadata. Every file
-- a tally or post-tally run stores is recorded in tally_document_provenance
-- in the transaction that stores it, with what it is:
--
-- - kind: 'sqlite' and 'xlsx' for the execution's files, else the key a
--   results row lists the file under ('tar_gz', 'tar_gz_pdfs', 'pdf', ...).
--   Post-tally takes its source SQLite only from a 'sqlite' row of the
--   results event its task names. NULL only on rows written before this
--   migration, which post-tally never takes as its source.
-- - election_id: the one Post (election) a per-Post file is of; NULL for a
--   file of the whole tally, which has every Post tally_results_provenance
--   records for its results event.
--
-- The rows stay immutable: the triggers of 1796120000000_tally_provenance
-- refuse every UPDATE (also of these columns) and every DELETE outside the
-- cascade from what they describe or the tenant's own reset. Adding the
-- columns updates no row.

ALTER TABLE sequent_backend.tally_document_provenance
    ADD COLUMN kind text,
    ADD COLUMN election_id uuid,
    ADD CONSTRAINT tally_document_provenance_kind_is_a_key
        CHECK (kind IS NULL OR kind ~ '^[a-z0-9_]{1,64}$');

CREATE INDEX tally_document_provenance_by_kind
    ON sequent_backend.tally_document_provenance
        (tenant_id, election_event_id, results_event_id, kind, created_at);
