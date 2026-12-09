-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- An enrollment application carries its Post's permission label, so that the
-- Post's reviewers list it in Approvals. Give the applications stored without
-- one the label an application created today gets (windmill
-- `services::application_post`): that of the Post its `embassy` option maps
-- to (the areas whose name or description equals it, else those whose
-- description contains it, all voting in one election), failing that of the
-- only Post its area votes in. Applications without such a Post, or whose
-- Post has no label, stay unlabelled. A label decides nothing about the
-- application, so its updated_at, which orders a voter's applications,
-- stays as it was.
ALTER TABLE sequent_backend.applications
    DISABLE TRIGGER set_sequent_backend_applications_updated_at;

WITH post_area AS (
    SELECT DISTINCT
        a.tenant_id,
        a.election_event_id,
        a.id AS area_id,
        lower(btrim(coalesce(a.name, ''))) AS name,
        lower(btrim(a.description)) AS description,
        el.id AS election_id
    FROM sequent_backend.area a
        JOIN sequent_backend.area_contest ac
            ON ac.area_id = a.id
            AND ac.tenant_id = a.tenant_id
            AND ac.election_event_id = a.election_event_id
        JOIN sequent_backend.contest con
            ON con.id = ac.contest_id
            AND con.tenant_id = a.tenant_id
            AND con.election_event_id = a.election_event_id
        JOIN sequent_backend.election el
            ON el.id = con.election_id
            AND el.tenant_id = a.tenant_id
            AND el.election_event_id = a.election_event_id
),
unlabelled AS (
    SELECT
        app.id,
        app.tenant_id,
        app.election_event_id,
        app.area_id,
        lower(btrim(app.applicant_data ->> 'embassy')) AS post_option
    FROM sequent_backend.applications app
    WHERE app.permission_label IS NULL OR btrim(app.permission_label) = ''
),
option_equal AS (
    SELECT u.id, array_agg(DISTINCT pa.election_id) AS elections
    FROM unlabelled u
        JOIN post_area pa
            ON pa.tenant_id = u.tenant_id
            AND pa.election_event_id = u.election_event_id
            AND pa.description IS NOT NULL
            AND (pa.name = u.post_option OR pa.description = u.post_option)
    WHERE u.post_option <> ''
    GROUP BY u.id
),
option_contained AS (
    SELECT u.id, array_agg(DISTINCT pa.election_id) AS elections
    FROM unlabelled u
        JOIN post_area pa
            ON pa.tenant_id = u.tenant_id
            AND pa.election_event_id = u.election_event_id
            AND strpos(pa.description, u.post_option) > 0
    WHERE u.post_option <> ''
        AND NOT EXISTS (SELECT 1 FROM option_equal e WHERE e.id = u.id)
    GROUP BY u.id
),
by_option AS (
    SELECT id, elections[1] AS election_id
    FROM option_equal
    WHERE cardinality(elections) = 1
    UNION ALL
    SELECT id, elections[1] AS election_id
    FROM option_contained
    WHERE cardinality(elections) = 1
),
by_area AS (
    SELECT u.id, (array_agg(DISTINCT pa.election_id))[1] AS election_id
    FROM unlabelled u
        JOIN post_area pa
            ON pa.tenant_id = u.tenant_id
            AND pa.election_event_id = u.election_event_id
            AND pa.area_id = u.area_id
    WHERE NOT EXISTS (SELECT 1 FROM by_option o WHERE o.id = u.id)
    GROUP BY u.id
    HAVING count(DISTINCT pa.election_id) = 1
),
post AS (
    SELECT id, election_id FROM by_option
    UNION ALL
    SELECT id, election_id FROM by_area
)
UPDATE sequent_backend.applications app
   SET permission_label = el.permission_label
  FROM post
    JOIN unlabelled u ON u.id = post.id
    JOIN sequent_backend.election el
        ON el.id = post.election_id
        AND el.tenant_id = u.tenant_id
        AND el.election_event_id = u.election_event_id
 WHERE app.id = u.id
   AND app.tenant_id = u.tenant_id
   AND app.election_event_id = u.election_event_id
   AND btrim(coalesce(el.permission_label, '')) <> '';

ALTER TABLE sequent_backend.applications
    ENABLE TRIGGER set_sequent_backend_applications_updated_at;
