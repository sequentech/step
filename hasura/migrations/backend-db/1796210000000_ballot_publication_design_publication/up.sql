-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Design Publish: a generated publication whose ballots the signers approved
-- as the event's signed design, through its own protected action, before the
-- keys ceremony. It is not for voting. These columns are separate from
-- published_at, which only the normal Publish sets with verified keys: no
-- voting, delivery, cast, opening or tally path reads them, and setting them
-- never sets published_at, so a later valid Publish of the same or a newer
-- publication remains possible. The signing request that authorized it is
-- recorded when Publish's rule needed signatures (none when it didn't); its
-- signatures are bound to the design-publication purpose and can't
-- authorize a live Publish. No role writes these through Hasura.
ALTER TABLE sequent_backend.ballot_publication
    ADD COLUMN design_published_at timestamptz,
    ADD COLUMN design_published_by text,
    ADD COLUMN design_signing_request_id uuid,
    ADD CONSTRAINT ballot_publication_design_published_together CHECK (
        (design_published_at IS NULL) = (design_published_by IS NULL)
        AND (design_signing_request_id IS NULL OR design_published_at IS NOT NULL)
    );

-- Like published_at, server authority: only the Design Publish execution, in
-- a trusted write, sets them, once. A design publication is not withdrawn by
-- editing the row; a later Publish or a newer publication supersedes it.
CREATE FUNCTION sequent_backend.guard_design_publication()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.design_published_at IS NOT NULL THEN
            RAISE EXCEPTION 'A publication is design published only through Design Publish'
                USING ERRCODE = '42501';
        END IF;
        RETURN NEW;
    END IF;
    IF ROW(OLD.design_published_at, OLD.design_published_by, OLD.design_signing_request_id)
       IS DISTINCT FROM
       ROW(NEW.design_published_at, NEW.design_published_by, NEW.design_signing_request_id) THEN
        IF NOT sequent_backend.trusted_write_allowed() OR OLD.design_published_at IS NOT NULL THEN
            RAISE EXCEPTION 'A publication is design published only through Design Publish, once'
                USING ERRCODE = '42501';
        END IF;
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER guard_design_publication
BEFORE INSERT OR UPDATE ON sequent_backend.ballot_publication
FOR EACH ROW EXECUTE FUNCTION sequent_backend.guard_design_publication();

-- The Design Publish protected action. Its requests are its own action, so
-- their signatures never count for an approve-configuration (Publish)
-- request. It has no rule of its own: it applies approve-configuration's, so
-- signing_rule keeps refusing a publish-design row.
-- The list also holds 'change-signing-rules' (meta#15516, step#4588), which
-- redefines this constraint with the same union: whichever of the two
-- migrations runs last, neither drops the other's action.
ALTER TABLE sequent_backend.signing_request
    DROP CONSTRAINT signing_request_action_known,
    ADD CONSTRAINT signing_request_action_known CHECK (action IN (
        'initialize-voting', 'open-voting', 'close-voting',
        'generate-election-returns', 'generate-reports', 'transmit-results',
        'approve-voter', 'authorize-manual-verification', 'approve-configuration',
        'change-signing-rules', 'key-ceremony', 'tally-key', 'publish-design'
    ));
