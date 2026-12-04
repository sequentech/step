-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Voter events of accepted votes, stored in the vote's transaction when the
-- election event publishes voter events, and removed once they are published
-- to the voter events queue. Tracked by Hasura for administrators to inspect,
-- with no permissions for any other role.
CREATE TABLE sequent_backend.voter_event_outbox (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    election_id uuid NOT NULL,
    area_id uuid NOT NULL,
    voter_id text NOT NULL,
    username text,
    -- Ties the row to the vote that stored it. Never published.
    ballot_id text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX voter_event_outbox_created_at_idx
    ON sequent_backend.voter_event_outbox (created_at);
