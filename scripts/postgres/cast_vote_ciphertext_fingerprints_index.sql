-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

\set ON_ERROR_STOP on

-- Run before the 1795026900000_cast_vote_ciphertext_fingerprints Hasura
-- migration on populated deployments, without --single-transaction. Reads and
-- casts continue during the build; the migration then reuses the column and
-- the index. Adding the column only changes the catalog, but it waits for the
-- table lock: lock_timeout keeps casts from queueing behind it, so rerun the
-- script if it times out. An interrupted build must be dropped and rebuilt;
-- never accept an invalid index.
SET lock_timeout = '5s';
ALTER TABLE sequent_backend.cast_vote
    ADD COLUMN IF NOT EXISTS ciphertext_fingerprints text[];
RESET lock_timeout;

CREATE INDEX CONCURRENTLY IF NOT EXISTS cast_vote_ciphertext_fingerprints_idx
    ON sequent_backend.cast_vote USING gin (ciphertext_fingerprints);
DO $$
BEGIN
    IF NOT (SELECT indisvalid FROM pg_index
            WHERE indexrelid = 'sequent_backend.cast_vote_ciphertext_fingerprints_idx'::regclass) THEN
        RAISE EXCEPTION 'cast_vote_ciphertext_fingerprints_idx is invalid; drop it concurrently and rerun this script';
    END IF;
END;
$$;
