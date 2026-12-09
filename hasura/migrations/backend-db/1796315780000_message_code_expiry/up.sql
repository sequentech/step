-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- When a code stops being valid, so the sweep can close a code whose
-- outcome stayed unknown once it can't be used; and the index it finds a
-- newer code to the same recipient by.
ALTER TABLE "sequent_backend"."message"
    ADD COLUMN "expires_at" timestamptz;

CREATE INDEX "message_code_recipient_idx"
    ON "sequent_backend"."message" ("tenant_id", "destination_digest", "created_at")
    WHERE "purpose" = 'OTP';
