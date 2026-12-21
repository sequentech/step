-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- sequentech/meta#15602: 1796240000000_election_test_post_label read
-- `election.alias`, which 1772358027729 renamed to `external_id`. PL/pgSQL
-- only resolves columns when the function runs, so every election insert or
-- relabel, and every area link, failed at commit with "column t.alias does
-- not exist". Same rule; only the column name changes.

CREATE OR REPLACE FUNCTION sequent_backend.check_test_election_post_label()
RETURNS trigger
LANGUAGE plpgsql
AS $$
DECLARE
    bad record;
    v_election uuid;
    v_area uuid;
BEGIN
    -- Only the Posts the written row touches: its election's areas, or the
    -- linked area.
    IF TG_TABLE_NAME = 'election' THEN
        v_election := NEW.id;
    ELSE
        v_area := NEW.area_id;
    END IF;
    SELECT t.id, t.external_id, t.permission_label,
           array_agg(DISTINCT btrim(o.permission_label) ORDER BY btrim(o.permission_label)) AS post_labels
      INTO bad
      FROM sequent_backend.election t
      JOIN sequent_backend.contest tc
        ON tc.tenant_id = t.tenant_id AND tc.election_event_id = t.election_event_id AND tc.election_id = t.id
      JOIN sequent_backend.area_contest ta
        ON ta.tenant_id = t.tenant_id AND ta.election_event_id = t.election_event_id AND ta.contest_id = tc.id
      JOIN sequent_backend.area_contest oa
        ON oa.tenant_id = t.tenant_id AND oa.election_event_id = t.election_event_id AND oa.area_id = ta.area_id
      JOIN sequent_backend.contest oc
        ON oc.tenant_id = t.tenant_id AND oc.election_event_id = t.election_event_id AND oc.id = oa.contest_id
      JOIN sequent_backend.election o
        ON o.tenant_id = t.tenant_id AND o.election_event_id = t.election_event_id AND o.id = oc.election_id
     WHERE t.tenant_id = NEW.tenant_id
       AND t.election_event_id = NEW.election_event_id
       AND btrim(coalesce(t.annotations->>'test_copy_of', '')) <> ''
       AND btrim(coalesce(o.annotations->>'test_copy_of', '')) = ''
       AND btrim(coalesce(o.permission_label, '')) <> ''
       AND (t.id = v_election OR o.id = v_election OR ta.area_id = v_area)
     GROUP BY t.id, t.external_id, t.permission_label
    HAVING NOT (btrim(coalesce(t.permission_label, '')) = ANY (array_agg(btrim(o.permission_label))))
     LIMIT 1;
    IF FOUND THEN
        RAISE EXCEPTION USING
            ERRCODE = 'check_violation',
            MESSAGE = format(
                'the TEST election %s carries %s, but its Post''s label is %s: a TEST election '
                'must carry the same permission label as its Post''s official election, not a '
                'separate TEST label (meta#15602)',
                coalesce(quote_literal(bad.external_id), bad.id::text),
                coalesce('permission label ' || quote_literal(bad.permission_label), 'no permission label'),
                array_to_string(ARRAY(SELECT quote_literal(l) FROM unnest(bad.post_labels) AS l), ' or ')
            );
    END IF;
    RETURN NULL;
END
$$;
