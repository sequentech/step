-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- What Hasura shows to the people of the two realms: their tenant, an election event with an election, and an area.
set search_path = sequent_backend, public;
insert into tenant (id, slug, is_active) values ('90505c8a-23a9-4cdf-a26b-4e19f6a097d5', 'example', true)
    on conflict do nothing;
insert into election_event (id, tenant_id, description, encryption_protocol, is_archived, presentation, status)
    values ('33f18502-a67c-4853-8333-a58630663559', '90505c8a-23a9-4cdf-a26b-4e19f6a097d5', 'An example', 'RSA256', false,
        '{"i18n": {"en": {"name": "Example election", "alias": "Example election"}}, "language_conf": {"enabled_language_codes": ["en", "es"], "default_language_code": "en"}}', '{}')
    on conflict do nothing;
insert into area (id, tenant_id, election_event_id, name)
    values ('bbbbbbbb-0000-4000-8000-000000000001', '90505c8a-23a9-4cdf-a26b-4e19f6a097d5', '33f18502-a67c-4853-8333-a58630663559', 'North')
    on conflict do nothing;
insert into election (id, tenant_id, election_event_id, description, presentation)
    values ('eeeeeeee-0000-4000-8000-000000000001', '90505c8a-23a9-4cdf-a26b-4e19f6a097d5', '33f18502-a67c-4853-8333-a58630663559', 'The council',
        '{"i18n": {"en": {"name": "The council", "alias": "The council"}}}')
    on conflict do nothing;
