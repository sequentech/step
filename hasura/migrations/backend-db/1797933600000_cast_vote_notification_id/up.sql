-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The migration waits for a lock on cast_vote, and casts queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

-- The notification a vote carries, by the ID its requests name it with.
-- NULL: the vote carries none.
ALTER TABLE sequent_backend.cast_vote
    ADD COLUMN IF NOT EXISTS notification_id uuid;
