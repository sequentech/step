-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The migration waits for a lock on cast_vote, and casts queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
-- It holds the table while it builds the index: on populated deployments,
-- run it outside a voting period.
SET LOCAL lock_timeout = '5s';

-- Built by 1796400000000_cast_vote_notification_columns until this index
-- took its place. The drop takes the strongest lock, so it goes first: a
-- migration that cannot have it gives up before the build, and one that has
-- it does not wait for anybody else.
DROP INDEX IF EXISTS sequent_backend.idx_cast_vote_notification_due;

-- The review_vote_notifications scan reads the due votes of each tenant
-- apart, so that a tenant with many does not keep the others' waiting.
CREATE INDEX IF NOT EXISTS idx_cast_vote_notification_due_by_tenant
ON sequent_backend.cast_vote (tenant_id, notification_next_attempt_at, created_at)
WHERE notification_status = 'pending';
