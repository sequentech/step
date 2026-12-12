-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- Vitrine format v2 (ML-DSA-44): a log has one key. Its 0x06 cosignature on each
-- checkpoint is also the checkpoint's log-time, so the separate log-time key goes.
ALTER TABLE "sequent_backend"."vitrine_log" DROP COLUMN IF EXISTS "log_time_vkey";
COMMENT ON COLUMN "sequent_backend"."vitrine_log"."vkey" IS
    'The log''s ML-DSA-44 0x06 vkey, named by its origin: it signs the log''s checkpoints and, as its derived note key, the log''s other notes.';
