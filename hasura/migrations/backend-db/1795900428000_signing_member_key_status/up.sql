-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- A member's server-held key is active until an officer disables it; a
-- disabled key signs nothing more, and the waiting requests that count its
-- signatures end. The key's row is its revocation state.
ALTER TABLE sequent_backend.signing_member_key
    ADD COLUMN status text NOT NULL DEFAULT 'active',
    ADD COLUMN disabled_at timestamptz,
    ADD COLUMN disabled_by text,
    ADD COLUMN disabled_by_name text,
    ADD COLUMN disabled_reason text,
    ADD CONSTRAINT signing_member_key_status CHECK (status IN ('active', 'disabled')),
    ADD CONSTRAINT signing_member_key_disabled CHECK ((
        CASE WHEN status = 'disabled' THEN
            disabled_at IS NOT NULL AND disabled_by IS NOT NULL
            AND char_length(btrim(disabled_reason)) BETWEEN 1 AND 500
        ELSE
            disabled_at IS NULL AND disabled_by IS NULL AND disabled_by_name IS NULL
            AND disabled_reason IS NULL
        END
    ) IS TRUE);

-- Disabling a key is an officer's decision, logged as their change. A key's
-- creation, which carries the wrapped key, is not logged this way.
CREATE TRIGGER audit_change AFTER UPDATE ON sequent_backend.signing_member_key
    FOR EACH ROW EXECUTE FUNCTION sequent_backend.audit_change();
