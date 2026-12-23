-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

DROP FUNCTION sequent_backend.audit_changes(text, jsonb, jsonb);
ALTER FUNCTION sequent_backend.audit_changes_without_provider_defaults(text, jsonb, jsonb)
    RENAME TO audit_changes;
