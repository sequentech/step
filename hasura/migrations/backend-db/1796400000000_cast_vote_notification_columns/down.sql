-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SET LOCAL lock_timeout = '5s';

DROP INDEX IF EXISTS sequent_backend.idx_cast_vote_notification_due;

ALTER TABLE sequent_backend.cast_vote
    DROP COLUMN IF EXISTS notification_next_attempt_at,
    DROP COLUMN IF EXISTS notification_status;

CREATE INDEX IF NOT EXISTS idx_cast_vote_notification_pending
ON sequent_backend.cast_vote (created_at)
WHERE annotations->'vote_notification'->>'status' = 'pending';
