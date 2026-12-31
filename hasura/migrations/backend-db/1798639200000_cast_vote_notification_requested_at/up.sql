-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The migration waits for a lock on cast_vote, and casts queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

-- From when a notification that an administrator sends again is retried, in
-- place of the time its vote was cast.
ALTER TABLE sequent_backend.cast_vote
    ADD COLUMN IF NOT EXISTS notification_requested_at timestamptz;
