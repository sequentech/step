-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SET LOCAL lock_timeout = '5s';

-- The IDs go back to the annotations of the votes, where the migration finds
-- them when it is applied again.
UPDATE sequent_backend.cast_vote
SET annotations = jsonb_set(
    coalesce(annotations, '{}'),
    '{vote_notification}',
    coalesce(annotations->'vote_notification', '{}')
        || jsonb_build_object('notification_id', notification_id)
)
WHERE notification_id IS NOT NULL;

ALTER TABLE sequent_backend.cast_vote
    DROP COLUMN IF EXISTS notification_id;
