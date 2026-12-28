-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Remove the backup grants and policy. The role is a cluster object other
-- databases may use, and stays, like the ledger roles of 1794700001000.
DO $$
DECLARE
    v_object record;
BEGIN
    IF NOT EXISTS (SELECT FROM pg_catalog.pg_roles WHERE rolname = 'sequent_backup_reader') THEN
        RETURN;
    END IF;
    EXECUTE 'SET LOCAL ROLE sequent_os_ledger_data_owner';
    DROP POLICY IF EXISTS backup_reader_read ON sequent_backend.operational_initialize_local_profile;
    REVOKE SELECT ON sequent_backend.operational_initialize_local_profile FROM sequent_backup_reader;
    EXECUTE 'RESET ROLE';
    FOR v_object IN
        SELECT c.oid::regclass AS relation, pg_catalog.pg_get_userbyid(c.relowner) AS owner
        FROM pg_catalog.pg_class AS c
        JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace
        WHERE n.nspname IN ('felix3_initialize_setup', 'felix3_initialize_attachment')
          AND c.relkind IN ('r', 'p', 'S')
    LOOP
        EXECUTE pg_catalog.format('SET LOCAL ROLE %I', v_object.owner);
        EXECUTE pg_catalog.format('REVOKE SELECT ON %s FROM sequent_backup_reader', v_object.relation);
        EXECUTE 'RESET ROLE';
    END LOOP;
    FOR v_object IN
        SELECT n.nspname, pg_catalog.pg_get_userbyid(n.nspowner) AS owner
        FROM pg_catalog.pg_namespace AS n
        WHERE n.nspname IN ('felix3_initialize_setup', 'felix3_initialize_attachment')
    LOOP
        EXECUTE pg_catalog.format('SET LOCAL ROLE %I', v_object.owner);
        EXECUTE pg_catalog.format('REVOKE USAGE ON SCHEMA %I FROM sequent_backup_reader', v_object.nspname);
        EXECUTE 'RESET ROLE';
    END LOOP;
END;
$$;
