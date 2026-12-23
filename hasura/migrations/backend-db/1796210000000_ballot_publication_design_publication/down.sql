-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The audit log keeps the design publication entries. Signing history is
-- never deleted: the action can't be removed while any request of it exists.
-- Only publish-design leaves the list; change-signing-rules (meta#15516)
-- stays, whichever migration ran first.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM sequent_backend.signing_request WHERE action = 'publish-design') THEN
        RAISE EXCEPTION 'Design Publish requests exist; their history is kept';
    END IF;
END;
$$;
ALTER TABLE sequent_backend.signing_request
    DROP CONSTRAINT signing_request_action_known,
    ADD CONSTRAINT signing_request_action_known CHECK (action IN (
        'initialize-voting', 'open-voting', 'close-voting',
        'generate-election-returns', 'generate-reports', 'transmit-results',
        'approve-voter', 'authorize-manual-verification', 'approve-configuration',
        'change-signing-rules', 'key-ceremony', 'tally-key'
    ));
DROP TRIGGER guard_design_publication ON sequent_backend.ballot_publication;
DROP FUNCTION sequent_backend.guard_design_publication();
ALTER TABLE sequent_backend.ballot_publication
    DROP CONSTRAINT ballot_publication_design_published_together,
    DROP COLUMN design_signing_request_id,
    DROP COLUMN design_published_by,
    DROP COLUMN design_published_at;
