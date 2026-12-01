-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- The last scheduled change applied to each lifecycle window of an election
-- (VOTE-LIFECYCLE, meta#15518): a change scheduled for an earlier time, such
-- as a stale retry, never overrides it. Internal to the scheduler: not
-- tracked by Hasura metadata, not exported or imported with an event.
CREATE TABLE sequent_backend.lifecycle_window_change (
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    election_id uuid NOT NULL,
    window_name text NOT NULL,
    state text NOT NULL,
    scheduled_at timestamptz NOT NULL,
    scheduled_event_id uuid NOT NULL,
    PRIMARY KEY (tenant_id, election_id, window_name),
    FOREIGN KEY (election_id, tenant_id, election_event_id)
        REFERENCES sequent_backend.election (id, tenant_id, election_event_id)
        ON DELETE CASCADE
);
