-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Internal server registry: deliberately not tracked by Hasura metadata.
-- The document a PDF was rendered from (render-document-pdf), the tally
-- session the render was bound to, and the Posts its source was a document
-- of when it was rendered. Only the render worker writes it, in the
-- transaction that stores the PDF, in the source document's own event. A
-- PDF is a document of its source's Posts: the document's editable name,
-- labels, annotations and media type never decide that.
--
-- The source and the tally session have no foreign key on purpose: deleting
-- the source must neither drop this row (the PDF would lose its Posts) nor
-- be blocked by it. The election_ids snapshot keeps the Posts after the
-- source is gone.
CREATE TABLE sequent_backend.rendered_document_source (
    document_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    election_event_id uuid NOT NULL,
    source_document_id uuid NOT NULL,
    tally_session_id uuid,
    election_ids uuid[] NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (document_id),
    CONSTRAINT rendered_document_source_not_itself
        CHECK (source_document_id <> document_id),
    CONSTRAINT rendered_document_source_of_its_document
        FOREIGN KEY (document_id)
        REFERENCES sequent_backend.document (id) ON DELETE CASCADE,
    CONSTRAINT rendered_document_source_of_its_event
        FOREIGN KEY (tenant_id, election_event_id)
        REFERENCES sequent_backend.election_event (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX rendered_document_source_by_source
    ON sequent_backend.rendered_document_source
        (tenant_id, election_event_id, source_document_id);
