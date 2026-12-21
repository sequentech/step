-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Seal at close becomes the default: only an explicit `do-not-seal` turns it
-- off. The policy is locked once voting has opened, so every event where it
-- already opened without sealing keeps that: it gets an explicit
-- `do-not-seal` first, while the old reading still holds and the lock sees
-- no change.
UPDATE "sequent_backend"."election_event" AS event
SET presentation = jsonb_set(
    CASE WHEN jsonb_typeof(event.presentation::jsonb) = 'object'
         THEN event.presentation::jsonb ELSE '{}'::jsonb END,
    '{ballot_box_seal_policy}',
    '"do-not-seal"'::jsonb
)
WHERE "sequent_backend"."ballot_box_seal_policy"(event.presentation::jsonb) = 'do-not-seal'
  AND (event.presentation::jsonb ->> 'ballot_box_seal_policy') IS DISTINCT FROM 'do-not-seal'
  AND "sequent_backend"."ballot_box_seal_voting_opened"(
      event.tenant_id, event.id, event.status::jsonb
  );

-- The seal policy as ElectionEventPresentation reads it: only `do-not-seal`
-- doesn't seal; anything else (missing, null, unknown) seals.
CREATE OR REPLACE FUNCTION "sequent_backend"."ballot_box_seal_policy"(presentation jsonb)
RETURNS text
LANGUAGE sql
IMMUTABLE
AS $$
    SELECT CASE
        WHEN presentation ->> 'ballot_box_seal_policy' = 'do-not-seal' THEN 'do-not-seal'
        ELSE 'seal-at-close'
    END;
$$;
