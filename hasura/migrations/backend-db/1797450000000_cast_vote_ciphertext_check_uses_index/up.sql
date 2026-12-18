-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- ALTER INDEX below locks the fingerprint index, and casts queue behind the
-- waiting migration: give up after 5 s and rerun it rather than block them.
SET LOCAL lock_timeout = '5s';

-- With fastupdate, every cast appended its fingerprints to one shared pending
-- list, every check read that whole list, and the cast that filled it moved
-- it into the index. Insert into the index directly instead. Turning
-- fastupdate off keeps what is already in the list, so move it first, while
-- casts continue, and then the few entries added before the lock.
SELECT gin_clean_pending_list('sequent_backend.cast_vote_ciphertext_fingerprints_idx');
ALTER INDEX sequent_backend.cast_vote_ciphertext_fingerprints_idx SET (fastupdate = off);
SELECT gin_clean_pending_list('sequent_backend.cast_vote_ciphertext_fingerprints_idx');

-- A ciphertext belongs to the voter who cast it first in the election event.
--
-- The planner can't estimate && against fingerprints it doesn't know yet, and
-- an EXISTS that it expects to stop early scanned every ballot of the event
-- instead of reading the index. count(*) has to read every match, so the
-- index wins at any table size, and planning each call with the cast's
-- fingerprints keeps a cached generic plan from bringing the scan back.
-- The planner expects more matches for each fingerprint it looks up at once,
-- and from about 30 contests encrypted separately it scanned every ballot
-- again, so look them up one at a time.
--
-- Keep count(*), the lookup per fingerprint, force_custom_plan and the
-- index's fastupdate = off when replacing this function or the index:
-- dropping any one of them makes every cast slow again.
CREATE OR REPLACE FUNCTION check_ciphertext_not_cast_by_other_voter()
RETURNS TRIGGER
SET plan_cache_mode = force_custom_plan
AS $$
DECLARE
  fingerprint text;
BEGIN
  IF NEW.ciphertext_fingerprints IS NULL
     OR cardinality(NEW.ciphertext_fingerprints) = 0 THEN
    RETURN NEW;
  END IF;

  -- Serialize inserts of the same ciphertext. Without this lock two voters
  -- casting it concurrently can both find no earlier row. Locks are taken in
  -- sorted order so that two ballots sharing several ciphertexts cannot
  -- deadlock.
  FOREACH fingerprint IN ARRAY (
    SELECT array_agg(DISTINCT f ORDER BY f)
    FROM unnest(NEW.ciphertext_fingerprints) AS f
  ) LOOP
    PERFORM pg_advisory_xact_lock(
      hashtextextended(
        NEW.tenant_id::text || ':' || NEW.election_event_id::text || ':' ||
        fingerprint,
        0
      )
    );
  END LOOP;

  FOREACH fingerprint IN ARRAY NEW.ciphertext_fingerprints LOOP
    IF (
      SELECT count(*)
      FROM sequent_backend.cast_vote cv
      WHERE cv.ciphertext_fingerprints && ARRAY[fingerprint]
        AND cv.tenant_id = NEW.tenant_id
        AND cv.election_event_id = NEW.election_event_id
        AND cv.voter_id_string IS DISTINCT FROM NEW.voter_id_string
    ) > 0 THEN
      RAISE EXCEPTION 'ciphertext_already_cast';
    END IF;
  END LOOP;
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;
