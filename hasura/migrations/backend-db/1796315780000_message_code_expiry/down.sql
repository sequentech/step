-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DROP INDEX IF EXISTS "sequent_backend"."message_code_recipient_idx";

ALTER TABLE "sequent_backend"."message"
    DROP COLUMN IF EXISTS "expires_at";
