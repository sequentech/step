-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- Harvest and Windmill read users, groups and roles from the database of Keycloak, not through its interfaces. These
-- views give the tables of Ironkeep the names that they ask for. They are for this stack: enough to see how far the
-- programs come. Nothing can be written through them, and secrets of credentials are left out.
set role ironkeep;
set search_path = keycloak, public;

create or replace view realm as
    select id, name, coalesce((doc ->> 'duplicateEmailsAllowed')::boolean, false) as duplicate_emails_allowed,
        coalesce((doc ->> 'enabled')::boolean, false) as enabled
    from public.realms;
create or replace view realm_attribute as
    select r.id as realm_id, a.key as name, a.value
    from public.realms r, jsonb_each_text(coalesce(r.doc -> 'attributes', '{}')) a;
create or replace view user_entity as
    select id, email, email_key as email_constraint, coalesce(email_verified, false) as email_verified, enabled,
        federation_link, first_name, last_name, realm_id, username, created_at as created_timestamp,
        service_client_id as service_account_client_link
    from public.users;
create or replace view user_attribute as
    select md5(u.id || ' ' || a.key || ' ' || v.place) as id, u.id as user_id, a.key as name, v.value
    from public.users u, jsonb_each(coalesce(u.attributes, '{}')) a,
        jsonb_array_elements_text(a.value) with ordinality v (value, place);
create or replace view user_required_action as
    select id as user_id, unnest(required_actions) as required_action from public.users;
create or replace view keycloak_group as
    select id, name, realm_id, coalesce(parent_id, ' ') as parent_group from public.groups;
create or replace view group_attribute as
    select md5(g.id || ' ' || a.key || ' ' || v.place) as id, g.id as group_id, a.key as name, v.value
    from public.groups g, jsonb_each(coalesce(g.attributes, '{}')) a,
        jsonb_array_elements_text(a.value) with ordinality v (value, place);
create or replace view user_group_membership as select group_id, user_id from public.user_groups;
create or replace view keycloak_role as
    select id, name, description, realm_id, client_id is not null as client_role, client_id as client from public.roles;
create or replace view composite_role as select parent_id as composite, child_id as child_role from public.role_composites;
create or replace view user_role_mapping as select role_id, user_id from public.user_roles;
create or replace view group_role_mapping as select role_id, group_id from public.group_roles;
create or replace view credential as
    select id, user_id, type, label as user_label, created_at as created_date from public.credentials;

-- As step's own set-up of the database (.devcontainer/postgresql/init.sh) has it
create extension if not exists unaccent with schema keycloak;
set search_path = keycloak;
CREATE OR REPLACE FUNCTION normalize_text(input_text TEXT)
    RETURNS TEXT AS $$
    BEGIN
    RETURN lower(
            regexp_replace(
                unaccent(btrim(input_text)),
                '[-\s]+', -- Match hyphens and whitespace
                '',
                'g'      -- Globally replace
            )
            );
    END;
    $$ LANGUAGE plpgsql IMMUTABLE;
reset search_path;

grant usage on schema keycloak to harvest_keycloak;
grant select on all tables in schema keycloak to harvest_keycloak;
