#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""ballot.py FOLDER: a publication with one ballot for the election of event.sql, which is open then.

It writes the files that Windmill puts into the bucket for documents into FOLDER, and prints the rows for the database of Hasura.
The key of the ballot is one for demonstrations: people can look at it and fill it in, and nothing can count it.
"""

import json
import sys
from pathlib import Path

TENANT = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5"
EVENT = "33f18502-a67c-4853-8333-a58630663559"
AREA = "bbbbbbbb-0000-4000-8000-000000000001"
ELECTION = "eeeeeeee-0000-4000-8000-000000000001"
PUBLICATION, ATTEMPT, STYLE, CONTEST = (f"dddddddd-0000-4000-8000-00000000000{n}" for n in range(1, 5))
LOG = f"electoral_log_{EVENT.replace('-', '')}"
ROOT = f"tenant-{TENANT}/event-{EVENT}/publication-{PUBLICATION}/{ATTEMPT}"

ids = {"tenant_id": TENANT, "election_event_id": EVENT, "election_id": ELECTION}
event = {
    "i18n": {"en": {"name": "Example election", "alias": "Example election"}},
    "language_conf": {"enabled_language_codes": ["en", "es"], "default_language_code": "en"},
}
election = {"i18n": {"en": {"name": "The council", "alias": "The council"}}}
candidates = [
    {
        **ids, "id": f"cccccccc-0000-4000-8000-00000000000{n}", "contest_id": CONTEST, "name": name,
        "presentation": {"is_explicit_invalid": False, "is_disabled": False, "is_category_list": False, "is_write_in": False, "sort_order": n},
    }
    for n, name in enumerate(("Anna Example", "Bruno Sample", "Carla Specimen"), 1)
]
contest = {
    **ids, "id": CONTEST, "name": "Who shall speak for the council?", "max_votes": 1, "min_votes": 0, "winning_candidates_num": 1,
    "voting_type": "first-past-the-post", "counting_algorithm": "plurality-at-large", "is_encrypted": True, "candidates": candidates,
}
ballot = {
    **ids, "id": STYLE, "area_id": AREA, "description": "The council", "contests": [contest],
    "public_key": {"public_key": "ajR/I9RqyOwbpsVRucSNOgXVLCvLpfQxCgPoXGQ2RF4", "is_demo": True},
    "area_presentation": {"allow_early_voting": "no_early_voting"},
    "election_event_presentation": event, "election_presentation": election, "election_dates": {},
}
channels = {"online": True, "kiosk": False}
files = {
    "event": {"id": EVENT, "description": "An example", "presentation": event, "status": None},
    f"election-{ELECTION}": {
        "id": ELECTION, "tenant_id": TENANT, "election_event_id": EVENT, "description": "The council", "presentation": election,
        "created_at": None, "last_updated_at": None, "labels": None, "is_consolidated_ballot_encoding": None,
        "spoil_ballot_option": None, "num_allowed_revotes": 1, "voting_channels": channels, "status": None,
    },
    f"summary-{STYLE}": {"id": STYLE, "area_presentation": ballot["area_presentation"], "election_dates": {}},
    f"style-{STYLE}": {
        **ids, "id": STYLE, "area_id": AREA, "ballot_publication_id": PUBLICATION, "ballot_eml": json.dumps(ballot),
        "ballot_signature": None, "created_at": None, "last_updated_at": None, "deleted_at": None, "labels": None, "annotations": None, "status": None,
    },
}
folder = Path(sys.argv[1], ROOT)
folder.mkdir(parents=True, exist_ok=True)
for name, content in files.items():
    (folder / f"{name}.json").write_text(json.dumps(content))

period = {"first_started_at": None, "last_started_at": None, "first_paused_at": None, "last_paused_at": None, "first_stopped_at": None, "last_stopped_at": None}
status = {"is_published": True, "voting_status": "OPEN", "kiosk_voting_status": "NOT_STARTED", "early_voting_status": "NOT_STARTED", "telephone_voting_status": "NOT_STARTED"}
status |= {f"{channel}voting_period_dates": period for channel in ("", "kiosk_", "early_", "telephone_")}
of_election = status | {"init_report": "ALLOWED", "allow_tally": "ALLOWED"}
print(f"""begin;
set local search_path = sequent_backend, public;
select set_config('sequent.trusted_write', 'on', true) \\g /dev/null
-- An event has its log before the voting opens
update election_event set bulletin_board_reference = '{json.dumps({"id": 1, "database_name": LOG, "is_archived": False})}'
    where id = '{EVENT}' and bulletin_board_reference is null;
update election_event set status = '{json.dumps(status)}' where id = '{EVENT}';
update election set status = '{json.dumps(of_election)}', voting_channels = '{json.dumps(channels)}', num_allowed_revotes = 1 where id = '{ELECTION}';
insert into ballot_publication (id, tenant_id, election_event_id, election_ids, is_generated, published_at, annotations)
    values ('{PUBLICATION}', '{TENANT}', '{EVENT}', array['{ELECTION}']::uuid[], true, now(), '{json.dumps({"ballot_files_v1": ROOT})}')
    on conflict do nothing;
insert into ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id)
    values ('{STYLE}', '{TENANT}', '{EVENT}', '{ELECTION}', '{AREA}', '{PUBLICATION}')
    on conflict do nothing;
commit;
\\connect electoral_log
insert into electoral_log_events (election_event_id, tenant_id, database_name) values ('{EVENT}', '{TENANT}', '{LOG}') on conflict do nothing;""")
