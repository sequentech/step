-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Internal server registry: deliberately not tracked by Hasura metadata.
-- What a tally wrote, as the tally worker knew it: the tally session a
-- results event was created for and the Posts (elections) it counted, and
-- the tally files that no results row lists (an execution's SQLite and the
-- XLSX made from it) with the results event they are of. Only windmill
-- writes it, in the transaction that inserts the results event or stores
-- the file, from the tally's own task arguments and results, never from
-- tally_session or tally_session_execution: admin-user may insert and edit
-- those, so they never decide a document's Posts or tally session.
--
-- The rows are never updated. They are deleted only inside the cascade from
-- what they describe (the results event, or the election event).

CREATE TABLE sequent_backend.tally_results_provenance (
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    results_event_id uuid NOT NULL,
    tally_session_id uuid NOT NULL,
    election_ids uuid[] NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (tenant_id, election_event_id, results_event_id),
    -- An empty list would read as "a document of no Post", open to every
    -- admin of the event.
    CONSTRAINT tally_results_provenance_lists_posts
        CHECK (cardinality(election_ids) > 0
            AND array_position(election_ids, NULL) IS NULL),
    CONSTRAINT tally_results_provenance_of_its_results
        FOREIGN KEY (results_event_id, tenant_id, election_event_id)
        REFERENCES sequent_backend.results_event (id, tenant_id, election_event_id)
        ON DELETE CASCADE,
    CONSTRAINT tally_results_provenance_of_its_event
        FOREIGN KEY (tenant_id, election_event_id)
        REFERENCES sequent_backend.election_event (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX tally_results_provenance_by_session
    ON sequent_backend.tally_results_provenance
        (tenant_id, election_event_id, tally_session_id);

-- The document has no foreign key on purpose: admin-user may delete a
-- document row and insert another with the same id, and that row must not
-- lose the Posts of the file stored under it.
CREATE TABLE sequent_backend.tally_document_provenance (
    document_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    results_event_id uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (document_id),
    CONSTRAINT tally_document_provenance_of_its_results
        FOREIGN KEY (tenant_id, election_event_id, results_event_id)
        REFERENCES sequent_backend.tally_results_provenance
            (tenant_id, election_event_id, results_event_id)
        ON DELETE CASCADE,
    CONSTRAINT tally_document_provenance_of_its_event
        FOREIGN KEY (tenant_id, election_event_id)
        REFERENCES sequent_backend.election_event (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX tally_document_provenance_by_results
    ON sequent_backend.tally_document_provenance
        (tenant_id, election_event_id, results_event_id);

-- Refuses any UPDATE, and a DELETE while what the row describes is still
-- there: inside the cascade from the results event (or from the election
-- event) that row is already gone, and any other deletion still sees it.
CREATE FUNCTION sequent_backend.tally_provenance_is_kept()
RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'UPDATE' THEN
        RAISE EXCEPTION '% of % is not allowed', TG_OP, TG_TABLE_NAME
            USING ERRCODE = 'integrity_constraint_violation',
                  CONSTRAINT = TG_ARGV[0];
    END IF;
    IF TG_TABLE_NAME = 'tally_results_provenance' THEN
        IF EXISTS (
            SELECT 1 FROM sequent_backend.results_event e
            WHERE e.tenant_id = OLD.tenant_id
                AND e.election_event_id = OLD.election_event_id
                AND e.id = OLD.results_event_id
        ) AND EXISTS (
            SELECT 1 FROM sequent_backend.election_event v
            WHERE v.tenant_id = OLD.tenant_id AND v.id = OLD.election_event_id
        ) THEN
            RAISE EXCEPTION 'tally provenance is deleted only with its results or event'
                USING ERRCODE = 'integrity_constraint_violation',
                      CONSTRAINT = TG_ARGV[0];
        END IF;
    ELSIF EXISTS (
        SELECT 1 FROM sequent_backend.tally_results_provenance p
        WHERE p.tenant_id = OLD.tenant_id
            AND p.election_event_id = OLD.election_event_id
            AND p.results_event_id = OLD.results_event_id
    ) AND EXISTS (
        SELECT 1 FROM sequent_backend.election_event v
        WHERE v.tenant_id = OLD.tenant_id AND v.id = OLD.election_event_id
    ) THEN
        RAISE EXCEPTION 'tally provenance is deleted only with its results or event'
            USING ERRCODE = 'integrity_constraint_violation',
                  CONSTRAINT = TG_ARGV[0];
    END IF;
    RETURN OLD;
END;
$$ LANGUAGE plpgsql;

-- A tenant reset (sequent.tenant_reset set to the tenant in its
-- transaction) deletes every row of the tenant, children first, so it
-- reaches these rows while their results event is still there: the DELETE
-- guard lets it through, as the other delete guards do
-- (1795700000000_tenant_reset). UPDATE is refused always.
CREATE TRIGGER tally_results_provenance_is_kept
    BEFORE UPDATE ON sequent_backend.tally_results_provenance
    FOR EACH ROW EXECUTE FUNCTION
        sequent_backend.tally_provenance_is_kept('tally_results_provenance_is_kept');
CREATE TRIGGER tally_results_provenance_is_kept_delete
    BEFORE DELETE ON sequent_backend.tally_results_provenance
    FOR EACH ROW WHEN (NOT sequent_backend.tenant_reset_allowed(OLD.tenant_id))
    EXECUTE FUNCTION
        sequent_backend.tally_provenance_is_kept('tally_results_provenance_is_kept');
CREATE TRIGGER tally_document_provenance_is_kept
    BEFORE UPDATE ON sequent_backend.tally_document_provenance
    FOR EACH ROW EXECUTE FUNCTION
        sequent_backend.tally_provenance_is_kept('tally_document_provenance_is_kept');
CREATE TRIGGER tally_document_provenance_is_kept_delete
    BEFORE DELETE ON sequent_backend.tally_document_provenance
    FOR EACH ROW WHEN (NOT sequent_backend.tenant_reset_allowed(OLD.tenant_id))
    EXECUTE FUNCTION
        sequent_backend.tally_provenance_is_kept('tally_document_provenance_is_kept');
