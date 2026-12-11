-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Voter events of accepted votes, stored in the vote's transaction when the
-- election event has vote notification settings, and removed once windmill's
-- relay has resolved them into notifications. Tracked by Hasura for
-- administrators to inspect, with no permissions for any other role.
CREATE TABLE sequent_backend.voter_event_outbox (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    election_id uuid NOT NULL,
    area_id uuid NOT NULL,
    voter_id text NOT NULL,
    username text,
    -- The elections the voter's session was authorized for, as a JSON array
    -- of IDs; NULL when they were not known. Never sent.
    authorized_election_ids text,
    -- The vote that stored the row. Never sent.
    cast_vote_id uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- The relay reads the rows in this order, each batch after the last row of
-- the one before.
CREATE INDEX voter_event_outbox_created_at_idx
    ON sequent_backend.voter_event_outbox (created_at, id);
