-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only
DO $$
BEGIN
    IF EXISTS (SELECT FROM sequent_backend.verified_cast_key_job
               WHERE roster_generation IS NULL) THEN
        RAISE EXCEPTION 'cannot downgrade: a cast vote key request was recorded without a roster binding';
    END IF;
END;
$$;
DROP FUNCTION sequent_backend.verified_cast_key_authorize_unrostered(uuid, uuid, bigint, text);
ALTER TABLE sequent_backend.verified_cast_key_job
    DROP CONSTRAINT verified_cast_key_job_roster_binding_whole,
    ALTER COLUMN roster_generation SET NOT NULL,
    ALTER COLUMN roster_sha256 SET NOT NULL;
ALTER TABLE sequent_backend.verified_cast_key_site DROP COLUMN roster_optional;
