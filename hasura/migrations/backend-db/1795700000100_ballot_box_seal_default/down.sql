-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The explicit `do-not-seal` written on events where voting had opened
-- stays: it reads the same under the old function.
CREATE OR REPLACE FUNCTION "sequent_backend"."ballot_box_seal_policy"(presentation jsonb)
RETURNS text
LANGUAGE sql
IMMUTABLE
AS $$
    SELECT CASE
        WHEN presentation ->> 'ballot_box_seal_policy' = 'seal-at-close' THEN 'seal-at-close'
        ELSE 'do-not-seal'
    END;
$$;
