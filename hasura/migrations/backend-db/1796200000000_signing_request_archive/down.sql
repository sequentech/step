-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Every request shows in the list again; the audit log keeps the archive
-- and unarchive entries.
ALTER TABLE sequent_backend.signing_request
    DROP CONSTRAINT signing_request_archived_by_with_at,
    DROP CONSTRAINT signing_request_archived_only_when_final,
    DROP COLUMN archived_by,
    DROP COLUMN archived_at;
