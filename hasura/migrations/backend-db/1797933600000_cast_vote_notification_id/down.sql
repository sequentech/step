-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SET LOCAL lock_timeout = '5s';

-- The IDs written before the column is dropped are all kept.
LOCK TABLE sequent_backend.cast_vote IN ACCESS EXCLUSIVE MODE;

-- The IDs go back to the annotations of the votes, where the migration finds
-- them when it is applied again. They take the place of the ones that an
-- earlier rollback left there.
UPDATE sequent_backend.cast_vote
SET annotations = jsonb_set(
    coalesce(annotations, '{}'),
    '{vote_notification}',
    coalesce(annotations->'vote_notification', '{}') - 'notification_id'
        || jsonb_strip_nulls(jsonb_build_object('notification_id', notification_id))
)
WHERE
    notification_id IS NOT NULL
    OR annotations->'vote_notification' ? 'notification_id';

ALTER TABLE sequent_backend.cast_vote
    DROP COLUMN IF EXISTS notification_id;
