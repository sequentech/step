# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Test real publication uploads, publication SQL and task progress against disposable PostgreSQL and local private S3."""
import os
import getpass
import subprocess
from voting_flow.database import local_database, ROOT

if __name__ == "__main__":
    tests = [
        "services::ballot_styles::publication_files::tests::publication_objects_and_authorized_references",
        "services::ballot_styles::ballot_publication::tests::publication_styles_are_read_once_a_page_at_a_time",
        "services::ballot_styles::ballot_publication::tests::paged_decoding_check_says_what_keeping_every_style_said",
        "postgres::ballot_publication::tests::publishing_keeps_newer_waiting_publications",
        "postgres::ballot_publication::tests::publishing_one_election_never_leaves_it_without_ballots",
        "postgres::ballot_publication::tests::a_publication_older_than_a_published_one_is_refused",
        "postgres::ballot_publication::tests::an_older_publication_without_a_list_of_elections_is_refused",
        "postgres::ballot_publication::tests::an_older_event_publication_keeps_the_ballots_of_a_later_election",
        "postgres::ballot_publication::tests::the_review_compares_with_what_voters_have",
        "postgres::ballot_publication::tests::annotations_are_merged",
        "postgres::tasks_execution::tests::progress_is_stored_only_while_the_task_runs",
        "postgres::tasks_execution::tests::a_status_write_adds_its_lines_to_the_logs",
        "services::import::import_users::tests::voters_are_created_in_chunks_or_not_at_all",
    ]
    with local_database() as database:
        for test in tests:
            result = subprocess.run(
                [
                    "cargo",
                    "test",
                    "--jobs",
                    "1",
                    "-p",
                    "windmill",
                    "--lib",
                    test,
                    "--",
                    "--ignored",
                    "--exact",
                ],
                cwd=ROOT / "packages",
                env={
                    **{key: value for key, value in os.environ.items() if not key.startswith(("HASURA_DB__", "KEYCLOAK_DB__"))},
                    "BALLOT_FILES_TEST_DSN": database.dsn,
                    "HASURA_DB__HOST": str(database.directory),
                    "HASURA_DB__PORT": "55432",
                    "HASURA_DB__DBNAME": "postgres",
                    "HASURA_DB__USER": getpass.getuser(),
                    "HASURA_DB__SSL_MODE": "Disable",
                    "KEYCLOAK_DB__HOST": str(database.directory),
                    "KEYCLOAK_DB__PORT": "55432",
                    "KEYCLOAK_DB__DBNAME": "postgres",
                    "KEYCLOAK_DB__USER": getpass.getuser(),
                    "KEYCLOAK_DB__SSL_MODE": "Disable",
                    "LOW_SQL_LIMIT": "1000",
                    "DEFAULT_SQL_LIMIT": "20",
                    "DEFAULT_SQL_BATCH_SIZE": "1000",
                    "CARGO_TARGET_DIR": os.environ.get("CARGO_TARGET_DIR", str(ROOT / "packages/windmill/rust-local-target")),
                },
                check=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )

            print(result.stdout)
            if "1 passed; 0 failed" not in result.stdout:
                raise RuntimeError(f"{test} did not execute")

        migration = (
            ROOT
            / "hasura/migrations/backend-db/1788808561206_ballot_style_voter_reference_index"
        )
        database.connection.execute((migration / "up.sql").read_text())
        valid = database.connection.execute(
            "SELECT indisvalid FROM pg_index WHERE indexrelid='sequent_backend.ballot_style_voter_reference_idx'::regclass"
        ).fetchone()
        assert valid == (True,)
        database.connection.execute((migration / "down.sql").read_text())
        assert database.connection.execute(
            "SELECT to_regclass('sequent_backend.ballot_style_voter_reference_idx')"
        ).fetchone() == (None,)
        print("Voter reference index migration and rollback passed")
