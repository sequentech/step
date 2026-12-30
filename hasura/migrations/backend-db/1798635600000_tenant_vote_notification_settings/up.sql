-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The vote notification settings of a tenant were the vote_notification key
-- of its settings, which its administrators write whole through GraphQL. In a
-- column of their own, which no role has there, only the
-- save_vote_notification_settings action changes them, once it has checked
-- them.
SET LOCAL lock_timeout = '5s';

ALTER TABLE sequent_backend.tenant
    ADD COLUMN IF NOT EXISTS vote_notification_settings jsonb;

UPDATE sequent_backend.tenant
SET vote_notification_settings = NULLIF(settings->'vote_notification', 'null'::jsonb),
    settings = settings - 'vote_notification'
WHERE jsonb_typeof(settings) = 'object'
  AND settings ? 'vote_notification';
