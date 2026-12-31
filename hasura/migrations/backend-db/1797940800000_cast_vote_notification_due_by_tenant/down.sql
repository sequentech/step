-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SET LOCAL lock_timeout = '5s';

DROP INDEX IF EXISTS sequent_backend.idx_cast_vote_notification_due_by_tenant;

CREATE INDEX IF NOT EXISTS idx_cast_vote_notification_due
ON sequent_backend.cast_vote (notification_next_attempt_at, created_at)
WHERE notification_status = 'pending';
