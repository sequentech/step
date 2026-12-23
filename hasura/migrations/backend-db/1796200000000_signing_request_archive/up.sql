-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- A finished signing request can be archived: put out of the default list
-- for everyone who reads the event's requests, and brought back at will.
-- Archiving is list metadata only. It changes neither the status, the
-- signatures, the export nor the audit history, and no trigger watches these
-- columns, so execution is unaffected. Only a request that can no longer move
-- (executed, cancelled, expired or failed) may be archived: a waiting or a
-- completed one may still need signatures or dispatch, so it is never hidden.
ALTER TABLE sequent_backend.signing_request
    ADD COLUMN archived_at timestamptz,
    ADD COLUMN archived_by text,
    ADD CONSTRAINT signing_request_archived_only_when_final CHECK (
        archived_at IS NULL OR status IN ('executed', 'cancelled', 'expired', 'failed')
    ),
    ADD CONSTRAINT signing_request_archived_by_with_at CHECK (
        (archived_at IS NULL) = (archived_by IS NULL)
    );
