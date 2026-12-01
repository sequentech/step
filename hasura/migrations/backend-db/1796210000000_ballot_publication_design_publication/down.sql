-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The audit log keeps the design publication entries.
DROP TRIGGER guard_design_publication ON sequent_backend.ballot_publication;
DROP FUNCTION sequent_backend.guard_design_publication();
ALTER TABLE sequent_backend.ballot_publication
    DROP CONSTRAINT ballot_publication_design_published_together,
    DROP COLUMN design_signing_request_id,
    DROP COLUMN design_published_by,
    DROP COLUMN design_published_at;
