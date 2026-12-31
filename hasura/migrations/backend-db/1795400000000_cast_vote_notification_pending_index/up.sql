-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The index build waits for a lock on cast_vote, and casts queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

-- Finds the votes whose vote notification is pending, for the
-- review_vote_notifications scan. Only those votes are in it, but building
-- it reads the whole table and keeps casts waiting meanwhile: on populated
-- deployments, build it first with CREATE INDEX CONCURRENTLY; IF NOT EXISTS
-- then reuses it.
CREATE INDEX IF NOT EXISTS idx_cast_vote_notification_pending
ON sequent_backend.cast_vote (created_at)
WHERE annotations->'vote_notification'->>'status' = 'pending';
