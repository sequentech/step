-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The tenants take turns, so that the votes of one whose endpoint is down
-- do not keep the others' waiting. Each half reads the tenant's part of
-- idx_cast_vote_notification_due_by_tenant in its order and stops at ten
-- votes for each voter to be listed, so a run costs the same however many
-- votes are waiting, and lists as many voters when each has several. The
-- second half orders by a column that is always NULL in it: the planner
-- matches the index's order only when all its columns are named.
WITH due AS (
    SELECT
        tenant.id AS tenant_id,
        vote.election_event_id,
        vote.voter_id_string,
        min(vote.due_at) AS due_at
    FROM sequent_backend.tenant
    CROSS JOIN LATERAL (
        (
            SELECT
                election_event_id,
                voter_id_string,
                notification_next_attempt_at AS due_at
            FROM sequent_backend.cast_vote
            WHERE tenant_id = tenant.id
              AND notification_status = 'pending'
              AND notification_next_attempt_at <= now()
              AND voter_id_string IS NOT NULL
            ORDER BY notification_next_attempt_at
            LIMIT 10 * $2::bigint
        )
        UNION ALL
        (
            SELECT
                election_event_id,
                voter_id_string,
                created_at + make_interval(secs => $1) AS due_at
            FROM sequent_backend.cast_vote
            WHERE tenant_id = tenant.id
              AND notification_status = 'pending'
              AND notification_next_attempt_at IS NULL
              AND created_at < now() - make_interval(secs => $1)
              AND voter_id_string IS NOT NULL
            ORDER BY notification_next_attempt_at, created_at
            LIMIT 10 * $2::bigint
        )
    ) AS vote
    GROUP BY tenant.id, vote.election_event_id, vote.voter_id_string
)
SELECT tenant_id, election_event_id, voter_id_string
FROM due
ORDER BY row_number() OVER (PARTITION BY tenant_id ORDER BY due_at), due_at
LIMIT $2;
