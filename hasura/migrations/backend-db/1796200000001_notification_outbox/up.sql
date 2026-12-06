-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Notifications the notifier service delivers to external endpoints, one per
-- plugin, election event and key. Rows are kept after delivery: they are the
-- record a reconciliation is built from. Tracked by Hasura for administrators
-- to inspect, with no permissions for any other role.
CREATE TABLE sequent_backend.notification_outbox (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    plugin text NOT NULL,
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    key text NOT NULL,
    event jsonb NOT NULL,
    status text NOT NULL DEFAULT 'pending',
    attempts integer NOT NULL DEFAULT 0,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    last_http_status integer,
    last_code text,
    last_error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    delivered_at timestamptz,
    CONSTRAINT notification_outbox_key UNIQUE (plugin, election_event_id, key)
);

CREATE INDEX notification_outbox_pending_idx
    ON sequent_backend.notification_outbox (next_attempt_at)
    WHERE status = 'pending';
