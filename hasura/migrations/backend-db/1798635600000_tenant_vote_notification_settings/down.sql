-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SET LOCAL lock_timeout = '5s';

UPDATE sequent_backend.tenant
SET settings = jsonb_set(
    CASE WHEN jsonb_typeof(settings) = 'object' THEN settings ELSE '{}'::jsonb END,
    '{vote_notification}',
    vote_notification_settings
)
WHERE vote_notification_settings IS NOT NULL;

ALTER TABLE sequent_backend.tenant DROP COLUMN IF EXISTS vote_notification_settings;
