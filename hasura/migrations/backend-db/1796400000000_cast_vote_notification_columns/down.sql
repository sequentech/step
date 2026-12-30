-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SET LOCAL lock_timeout = '5s';

DROP INDEX IF EXISTS sequent_backend.idx_cast_vote_notification_due;

-- The states go back to the annotations of the votes, where the migration
-- finds them when it is applied again.
UPDATE sequent_backend.cast_vote
SET annotations = jsonb_set(
    coalesce(annotations, '{}'),
    '{vote_notification}',
    coalesce(annotations->'vote_notification', '{}') - 'next_attempt_at'
        || jsonb_strip_nulls(jsonb_build_object(
            'status', notification_status,
            'next_attempt_at', notification_next_attempt_at
        ))
)
WHERE notification_status IS NOT NULL;

ALTER TABLE sequent_backend.cast_vote
    DROP COLUMN IF EXISTS notification_next_attempt_at,
    DROP COLUMN IF EXISTS notification_status;
