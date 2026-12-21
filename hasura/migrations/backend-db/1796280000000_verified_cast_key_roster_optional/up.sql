-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- meta#15668: a registered receiver whose installation chose, at site
-- registration, to seal every new verified event without an active
-- portal-managed roster (the OVCS airgap). The package itself is still
-- verified by the importer under the tenant's existing package policy; this
-- only lets its cast-vote key request be recorded without a roster binding.
-- Nothing changes for a site without the opt-in (the default), and nothing
-- here touches packages, rosters, digests or events already in progress.
GRANT CREATE ON SCHEMA sequent_backend
    TO sequent_os_ledger_data_owner, sequent_os_ledger_api_owner;

ALTER TABLE sequent_backend.verified_cast_key_site
    ADD COLUMN roster_optional boolean NOT NULL DEFAULT false;

ALTER TABLE sequent_backend.verified_cast_key_job
    ALTER COLUMN roster_generation DROP NOT NULL,
    ALTER COLUMN roster_sha256 DROP NOT NULL,
    ADD CONSTRAINT verified_cast_key_job_roster_binding_whole
        CHECK ((roster_generation IS NULL) = (roster_sha256 IS NULL));

CREATE FUNCTION sequent_backend.verified_cast_key_authorize_unrostered(
    p_tenant uuid, p_event uuid, p_revision bigint, p_manifest text
) RETURNS boolean LANGUAGE plpgsql SECURITY DEFINER
SET search_path = pg_catalog, sequent_backend, pg_temp
AS $$
BEGIN
    -- Same seam and checks as verified_cast_key_authorize: the new event and
    -- its verified package record must be written by this very transaction.
    IF NOT EXISTS (SELECT FROM verified_cast_key_site AS s
                   WHERE s.tenant_id = p_tenant AND s.roster_optional)
       OR NOT EXISTS (SELECT FROM election_event AS e
                      WHERE (e.tenant_id, e.id) = (p_tenant, p_event)
                        AND e.xmin = pg_current_xact_id()::xid)
       OR NOT EXISTS (SELECT FROM configuration_package AS p
                      WHERE (p.tenant_id, p.election_event_id, p.revision, p.manifest_sha256)
                          = (p_tenant, p_event, p_revision, p_manifest)
                        AND p.xmin = pg_current_xact_id()::xid)
    THEN
        RETURN false;
    END IF;
    PERFORM cast_vote_seal_lock(p_tenant, p_event);
    IF NOT cast_vote_seal_voting_not_started(p_tenant, p_event)
       OR NOT cast_vote_seal_require(p_tenant, p_event) THEN
        RETURN false;
    END IF;
    INSERT INTO verified_cast_key_job
        (tenant_id, election_event_id, revision, manifest_sha256, roster_generation, roster_sha256)
    VALUES (p_tenant, p_event, p_revision, p_manifest, NULL, NULL)
    ON CONFLICT DO NOTHING;
    RETURN EXISTS (SELECT FROM verified_cast_key_job AS j
                   WHERE (j.tenant_id, j.election_event_id, j.revision, j.manifest_sha256)
                       = (p_tenant, p_event, p_revision, p_manifest)
                     AND j.roster_generation IS NULL AND j.roster_sha256 IS NULL);
END;
$$;

REVOKE ALL ON FUNCTION
    sequent_backend.verified_cast_key_authorize_unrostered(uuid, uuid, bigint, text)
    FROM PUBLIC;
ALTER FUNCTION sequent_backend.verified_cast_key_authorize_unrostered(uuid, uuid, bigint, text)
    OWNER TO sequent_os_ledger_api_owner;
GRANT EXECUTE ON FUNCTION
    sequent_backend.verified_cast_key_authorize_unrostered(uuid, uuid, bigint, text)
    TO sequent_os_verified_cast_key_importer;

REVOKE CREATE ON SCHEMA sequent_backend
    FROM sequent_os_ledger_data_owner, sequent_os_ledger_api_owner;
