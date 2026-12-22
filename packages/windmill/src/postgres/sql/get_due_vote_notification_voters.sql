-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Each half reads idx_cast_vote_notification_due in its order and stops at
-- the limit, so a run costs the same however many votes are waiting. The
-- second half orders by a column that is always NULL in it: the planner
-- matches the index's order only when both its columns are named.
WITH due AS (
    (
        SELECT
            tenant_id,
            election_event_id,
            voter_id_string,
            notification_next_attempt_at AS due_at
        FROM sequent_backend.cast_vote
        WHERE notification_status = 'pending'
          AND notification_next_attempt_at <= now()
          AND voter_id_string IS NOT NULL
        ORDER BY notification_next_attempt_at
        LIMIT $2
    )
    UNION ALL
    (
        SELECT
            tenant_id,
            election_event_id,
            voter_id_string,
            created_at + make_interval(secs => $1) AS due_at
        FROM sequent_backend.cast_vote
        WHERE notification_status = 'pending'
          AND notification_next_attempt_at IS NULL
          AND created_at < now() - make_interval(secs => $1)
          AND voter_id_string IS NOT NULL
        ORDER BY notification_next_attempt_at, created_at
        LIMIT $2
    )
)
SELECT tenant_id, election_event_id, voter_id_string
FROM due
GROUP BY tenant_id, election_event_id, voter_id_string
ORDER BY min(due_at)
LIMIT $2;
