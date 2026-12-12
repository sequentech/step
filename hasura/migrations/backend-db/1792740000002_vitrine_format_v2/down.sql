-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- Format v1 logs had a separate log-time key; rows created under format v2 have none.
ALTER TABLE "sequent_backend"."vitrine_log" ADD COLUMN IF NOT EXISTS "log_time_vkey" text NOT NULL DEFAULT '';
ALTER TABLE "sequent_backend"."vitrine_log" ALTER COLUMN "log_time_vkey" DROP DEFAULT;
