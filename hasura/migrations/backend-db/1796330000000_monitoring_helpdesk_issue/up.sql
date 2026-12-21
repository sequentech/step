-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Helpdesk issues recorded in Step until a helpdesk system is connected.
-- The Dashboard's Helpdesk source counts them. An issue may concern no one
-- Post, and keeps its Post when that Post leaves the event, so election_id
-- has no foreign key. A connected helpdesk names its own issues by
-- external_id. Written and read by harvest and windmill only; not tracked
-- in Hasura, whose actions reach it through harvest.
CREATE TABLE sequent_backend.monitoring_helpdesk_issue (
    id uuid NOT NULL DEFAULT gen_random_uuid() PRIMARY KEY,
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    election_id uuid,
    region text CHECK (btrim(region) <> '' AND char_length(region) <= 200),
    category text NOT NULL
        CHECK (btrim(category) <> '' AND char_length(category) <= 100),
    status text NOT NULL DEFAULT 'OPEN'
        CHECK (status IN ('OPEN', 'IN_PROGRESS', 'RESOLVED')),
    reported_at timestamptz NOT NULL DEFAULT now() CHECK (isfinite(reported_at)),
    resolved_at timestamptz CHECK (isfinite(resolved_at)),
    external_id text
        CHECK (btrim(external_id) <> '' AND char_length(external_id) <= 200),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT monitoring_helpdesk_issue_resolved_when_resolved
        CHECK ((status = 'RESOLVED') = (resolved_at IS NOT NULL)),
    CONSTRAINT monitoring_helpdesk_issue_resolved_after_reported
        CHECK (resolved_at >= reported_at),
    CONSTRAINT monitoring_helpdesk_issue_of_its_tenant
        FOREIGN KEY (tenant_id, election_event_id)
        REFERENCES sequent_backend.election_event (tenant_id, id) ON DELETE CASCADE
);

CREATE UNIQUE INDEX monitoring_helpdesk_issue_external_id
    ON sequent_backend.monitoring_helpdesk_issue (tenant_id, election_event_id, external_id)
    WHERE external_id IS NOT NULL;
CREATE INDEX monitoring_helpdesk_issue_reported_at
    ON sequent_backend.monitoring_helpdesk_issue (tenant_id, election_event_id, reported_at);

CREATE TRIGGER set_sequent_backend_monitoring_helpdesk_issue_updated_at
    BEFORE UPDATE ON sequent_backend.monitoring_helpdesk_issue
    FOR EACH ROW EXECUTE PROCEDURE sequent_backend.set_current_timestamp_updated_at();

-- TRUNCATE skips the row triggers.
CREATE TRIGGER monitoring_helpdesk_issue_is_not_truncated
    BEFORE TRUNCATE ON sequent_backend.monitoring_helpdesk_issue
    FOR EACH STATEMENT
    EXECUTE FUNCTION sequent_backend.monitoring_refuse_change('monitoring_helpdesk_issue_is_not_truncated');

-- Who recorded an issue or changed its status is in the audit log.
CREATE TRIGGER audit_change AFTER INSERT OR UPDATE OR DELETE
    ON sequent_backend.monitoring_helpdesk_issue
    FOR EACH ROW EXECUTE FUNCTION sequent_backend.audit_change();
