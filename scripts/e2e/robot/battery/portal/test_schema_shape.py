# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Every table column the portal libraries read exists in the repo's Hasura metadata."""

import re
import unittest
from pathlib import Path

from scripts.e2e.robot.battery.common.BatteryElection import KINDS

PORTAL = Path(__file__).parent
ROOT = PORTAL.parents[4]
TABLES = ROOT / "hasura/metadata/databases/backend-db/tables"
LIBRARIES = ("BallotBehaviour.py", "BallotLayout.py", "PortalVoter.py", "shared_events.py")

# `rows: sequent_backend_x(where: {...}) { a b c }` in a GraphQL string.
QUERY = re.compile(r"(sequent_backend_[a-z_]+)\s*\((?:[^()]|\([^()]*\))*\)\s*\{([^{}]*)\}")
STORED_ROWS = re.compile(r'stored_rows\(\s*"([a-z_]+)"\s*,\s*"([^"]+)"\s*\)')


def columns(table):
    text = (TABLES / f"{table}.yaml").read_text()
    return set(re.findall(r"^\s*- ([a-z_][a-z0-9_]*)\s*$", text, re.MULTILINE))


def reads(source):
    """(table, column) pairs read by the GraphQL selections and stored_rows calls in `source`."""
    found = []
    for table, fields in QUERY.findall(source):
        found += [(table, field) for field in fields.split()]
    for kind, fields in STORED_ROWS.findall(source):
        found += [(KINDS[kind][1], field) for field in fields.split()]
    return found


class SchemaShape(unittest.TestCase):
    def test_every_column_the_portal_libraries_read_is_in_the_hasura_metadata(self):
        missing = []
        count = 0
        for name in LIBRARIES:
            for table, column in reads((PORTAL / name).read_text()):
                count += 1
                if column not in columns(table):
                    missing.append(f"{name}: {table}.{column}")
        self.assertGreater(count, 5)
        self.assertEqual(missing, [])

    def test_a_name_column_on_the_election_table_is_caught(self):
        self.assertNotIn("name", columns("sequent_backend_election"))
        source = 'self.election.stored_rows("election", "id name presentation")'
        bad = [pair for pair in reads(source) if pair[1] not in columns(pair[0])]
        self.assertEqual(bad, [("sequent_backend_election", "name")])

    def test_the_cast_vote_query_is_read(self):
        source = '"""rows: sequent_backend_cast_vote(where: {tenant_id: {_eq: $tenant}}) { election_id ballot_id }"""'
        self.assertEqual(reads(source), [("sequent_backend_cast_vote", "election_id"),
                                         ("sequent_backend_cast_vote", "ballot_id")])


if __name__ == "__main__":
    unittest.main()
