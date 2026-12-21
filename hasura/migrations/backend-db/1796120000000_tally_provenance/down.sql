-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DROP TRIGGER IF EXISTS tally_document_provenance_is_kept_delete
    ON sequent_backend.tally_document_provenance;
DROP TRIGGER IF EXISTS tally_results_provenance_is_kept_delete
    ON sequent_backend.tally_results_provenance;
DROP TRIGGER IF EXISTS tally_document_provenance_is_kept
    ON sequent_backend.tally_document_provenance;
DROP TRIGGER IF EXISTS tally_results_provenance_is_kept
    ON sequent_backend.tally_results_provenance;
DROP TABLE IF EXISTS sequent_backend.tally_document_provenance;
DROP TABLE IF EXISTS sequent_backend.tally_results_provenance;
DROP FUNCTION IF EXISTS sequent_backend.tally_provenance_is_kept();
