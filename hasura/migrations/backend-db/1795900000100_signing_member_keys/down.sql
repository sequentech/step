-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DELETE FROM sequent_backend.signing_approval WHERE member_key_id IS NOT NULL;
ALTER TABLE sequent_backend.signing_approval
    DROP CONSTRAINT signing_approval_evidence,
    DROP CONSTRAINT signing_approval_with_its_member_key,
    DROP COLUMN member_key_id;
DROP TABLE sequent_backend.signing_member_key;
