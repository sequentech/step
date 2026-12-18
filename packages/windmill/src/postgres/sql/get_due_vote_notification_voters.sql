-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

SELECT tenant_id, election_event_id, voter_id_string
FROM sequent_backend.cast_vote
WHERE notification_status = 'pending'
  AND voter_id_string IS NOT NULL
  AND (notification_next_attempt_at <= now()
       OR (notification_next_attempt_at IS NULL
           AND created_at < now() - make_interval(secs => $1)))
GROUP BY tenant_id, election_event_id, voter_id_string
ORDER BY min(COALESCE(notification_next_attempt_at, created_at))
LIMIT $2;
