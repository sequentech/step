-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

WITH overdue AS (
    SELECT tenant_id, election_event_id, id
    FROM sequent_backend.cast_vote
    WHERE annotations->'vote_notification'->>'status' = 'pending'
      AND COALESCE(
              (annotations->'vote_notification'->>'next_attempt_at')::timestamptz,
              created_at) < now() - make_interval(secs => $1)
    ORDER BY created_at
    LIMIT $2
    FOR UPDATE SKIP LOCKED)
UPDATE sequent_backend.cast_vote AS vote
SET annotations = jsonb_set(vote.annotations,
        '{vote_notification,next_attempt_at}', to_jsonb(now()))
FROM overdue
WHERE vote.tenant_id = overdue.tenant_id
  AND vote.election_event_id = overdue.election_event_id
  AND vote.id = overdue.id
RETURNING vote.tenant_id, vote.election_event_id, vote.id,
    COALESCE((vote.annotations->'vote_notification'->>'attempts')::bigint, 0) AS attempts;
