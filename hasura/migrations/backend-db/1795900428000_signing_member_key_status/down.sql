-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DROP TRIGGER IF EXISTS audit_change ON sequent_backend.signing_member_key;
ALTER TABLE sequent_backend.signing_member_key
    DROP CONSTRAINT signing_member_key_disabled,
    DROP CONSTRAINT signing_member_key_status,
    DROP COLUMN disabled_reason,
    DROP COLUMN disabled_by_name,
    DROP COLUMN disabled_by,
    DROP COLUMN disabled_at,
    DROP COLUMN status;
