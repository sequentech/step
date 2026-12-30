-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The migration waits for a lock on cast_vote, and casts queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
-- It holds the table while it copies the states kept in the annotations: on
-- populated deployments, run it outside a voting period.
SET LOCAL lock_timeout = '5s';

-- The state of a vote's notification, and when a pending one is due. NULL:
-- the vote was cast while its votes were not notified of.
ALTER TABLE sequent_backend.cast_vote
    ADD COLUMN IF NOT EXISTS notification_status text,
    ADD COLUMN IF NOT EXISTS notification_next_attempt_at timestamptz;

-- The state kept until now, or by the rollback of this migration, in the
-- vote's annotations. The elections the session was authorized for stay
-- there.
UPDATE sequent_backend.cast_vote
SET
    notification_status = annotations->'vote_notification'->>'status',
    notification_next_attempt_at = CASE
        WHEN annotations->'vote_notification'->>'status' = 'pending'
        THEN (annotations->'vote_notification'->>'next_attempt_at')::timestamptz
    END
WHERE
    notification_status IS NULL
    AND annotations->'vote_notification'->>'status' IN
        ('pending', 'delivered', 'failed', 'expired', 'not_due');

-- Built by 1795400000000_cast_vote_notification_pending_index until it was
-- emptied.
DROP INDEX IF EXISTS sequent_backend.idx_cast_vote_notification_pending;
