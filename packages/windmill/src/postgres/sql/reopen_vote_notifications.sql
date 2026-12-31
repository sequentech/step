-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- Leaves the notifications of the next voters of an election event pending
-- again: all the votes of these voters that are in one of the statuses $3, or
-- in none when $4. The next voters are the ones after $5, as many as the first
-- $6 votes belong to. The first of them is due at $7, and each of the others
-- $8 seconds after the one before.
--
-- A discarded vote is one of them when it has a status: it can carry the
-- notification that another vote of its voter gives now.
--
-- Read by voter, a page takes cast_vote_participation_event_idx in its order
-- and stops at its last voter, also in an election event the planner has no
-- statistics on.
WITH page AS (
    SELECT
        id,
        voter_id_string,
        $7::timestamptz + make_interval(
            secs => (dense_rank() OVER (ORDER BY voter_id_string) - 1) * $8::float8
        ) AS due_at
    FROM (
        SELECT id, voter_id_string
        FROM sequent_backend.cast_vote
        WHERE
            tenant_id = $1 AND
            election_event_id = $2 AND
            voter_id_string > $5 AND
            (
                notification_status = ANY($3::text[]) OR
                ($4 AND notification_status IS NULL AND status <> 'discarded')
            ) AND
            election_id IS NOT NULL AND
            area_id IS NOT NULL AND
            created_at IS NOT NULL
        ORDER BY voter_id_string
        FETCH FIRST $6 ROWS WITH TIES
    ) AS vote
),
-- The statuses are checked again: another request can have left the vote
-- pending since the page was read, or its voter can have been disabled, which
-- discards it.
marked AS (
    UPDATE sequent_backend.cast_vote AS vote
    SET
        notification_status = 'pending',
        notification_next_attempt_at = page.due_at,
        notification_requested_at = page.due_at
    FROM page
    WHERE
        vote.id = page.id AND
        (
            vote.notification_status = ANY($3::text[]) OR
            ($4 AND vote.notification_status IS NULL AND vote.status <> 'discarded')
        )
    RETURNING vote.id
)
SELECT
    (SELECT count(*) FROM marked) AS votes,
    count(DISTINCT voter_id_string) AS voters,
    max(voter_id_string) AS last_voter
FROM page
