-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Read access for database backups to the objects the operational signing
-- ledger keeps away from every other role (meta#15800). Without it pg_dump, run
-- as the tenant's backup login, stops on the first of them and the database is
-- not backed up.
--
-- sequent_backup_reader is a NOLOGIN group role. The deployment makes the
-- tenant's backup login (e.g. ovcs_pg_backup) its only member; it is never a
-- member of another role. It gets SELECT only, and a SELECT policy on the one
-- ledger table with row-level security, so pg_dump --enable-row-security
-- dumps every row. No other role's access changes.
--
-- The role is created here when the migrator may create roles. On Cloud SQL it
-- may not: the deployment creates the role first. If it is missing anyway,
-- nothing is granted and the migration still succeeds (pg-backup then fails
-- loudly on these objects, as before); migrating again after the role exists
-- does not happen, so create it before this migration runs.
--
-- Privilege checks in later migrations that list the allowed grantees of these
-- objects must allow sequent_backup_reader (SELECT on tables, USAGE on the two
-- felix3 schemas, the policy backup_reader_read).
DO $$
DECLARE
    v_role pg_catalog.pg_roles%ROWTYPE;
    v_object record;
BEGIN
    IF NOT EXISTS (SELECT FROM pg_catalog.pg_roles WHERE rolname = 'sequent_backup_reader') THEN
        BEGIN
            CREATE ROLE sequent_backup_reader NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
        EXCEPTION
            WHEN duplicate_object OR unique_violation THEN NULL;
            WHEN insufficient_privilege THEN
                RAISE NOTICE 'sequent_backup_reader does not exist and % may not create roles: no backup grants', current_user;
                RETURN;
        END;
    END IF;
    SELECT * INTO STRICT v_role FROM pg_catalog.pg_roles WHERE rolname = 'sequent_backup_reader';
    IF v_role.rolcanlogin OR v_role.rolsuper OR v_role.rolcreatedb OR v_role.rolcreaterole
          OR v_role.rolreplication OR v_role.rolbypassrls THEN
        RAISE EXCEPTION 'sequent_backup_reader exists with login or administrative attributes';
    END IF;
    IF EXISTS (SELECT FROM pg_catalog.pg_auth_members WHERE member = v_role.oid) THEN
        RAISE EXCEPTION 'sequent_backup_reader must not be a member of another role';
    END IF;

    -- Each grant as the object's owner: the migrator is a member of the ledger
    -- owner roles (1794700001000), and a superuser may act as any of them.
    EXECUTE 'SET LOCAL ROLE sequent_os_ledger_data_owner';
    GRANT SELECT ON sequent_backend.operational_initialize_local_profile TO sequent_backup_reader;
    CREATE POLICY backup_reader_read ON sequent_backend.operational_initialize_local_profile
        FOR SELECT TO sequent_backup_reader USING (true);
    EXECUTE 'RESET ROLE';

    FOR v_object IN
        SELECT n.nspname, pg_catalog.pg_get_userbyid(n.nspowner) AS owner
        FROM pg_catalog.pg_namespace AS n
        WHERE n.nspname IN ('felix3_initialize_setup', 'felix3_initialize_attachment')
    LOOP
        EXECUTE pg_catalog.format('SET LOCAL ROLE %I', v_object.owner);
        EXECUTE pg_catalog.format('GRANT USAGE ON SCHEMA %I TO sequent_backup_reader', v_object.nspname);
        EXECUTE 'RESET ROLE';
    END LOOP;
    FOR v_object IN
        SELECT c.oid::regclass AS relation, pg_catalog.pg_get_userbyid(c.relowner) AS owner
        FROM pg_catalog.pg_class AS c
        JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace
        WHERE n.nspname IN ('felix3_initialize_setup', 'felix3_initialize_attachment')
          AND c.relkind IN ('r', 'p', 'S')
    LOOP
        EXECUTE pg_catalog.format('SET LOCAL ROLE %I', v_object.owner);
        EXECUTE pg_catalog.format('GRANT SELECT ON %s TO sequent_backup_reader', v_object.relation);
        EXECUTE 'RESET ROLE';
    END LOOP;
END;
$$;
