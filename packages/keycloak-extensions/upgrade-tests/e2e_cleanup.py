#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

"""Deletes what the e2e scripts created: the e2e election event (its realm, voters, IdPs and flows
go with it and its CA rows cascade), the upstream realm, the test PKI and the test admin.
"""

import shutil
import sys
from functools import partial

from common import (
    OUT,
    Checks,
    data,
    delete_election_event,
    delete_leftover_realm,
    delete_test_admin,
    election_event_exists,
    forget_state,
    graphql_admin,
    keycloak,
    load_state,
)


def delete_e2e_event(checks: Checks, event_id: str) -> None:
    if election_event_exists(event_id):
        deleted = delete_election_event(checks, event_id)
    else:
        checks.skip("delete e2e event", "already deleted")
        deleted = delete_leftover_realm(checks, event_id)
    remaining = data(
        graphql_admin(
            "query($e:uuid!){sequent_backend_certificate_authority_aggregate(where:{election_event_id:{_eq:$e}}){aggregate{count}}}",
            {"e": event_id},
        ),
        "sequent_backend_certificate_authority_aggregate",
    )
    count = ((remaining or {}).get("aggregate") or {}).get("count")
    if checks.check("CA rows removed", count == 0, f"{count} left") and deleted:
        forget_state("e2e_event_id")


def delete_upstream_realm(checks: Checks, realm: str) -> None:
    # 404: already deleted, or never created.
    status = keycloak("DELETE", f"/{realm}").status
    if checks.check("delete upstream realm", status in (204, 404), f"HTTP {status}"):
        forget_state("e2e_upstream_realm")


def main() -> int:
    state = load_state()
    checks = Checks()
    # A failed part keeps its entry in state.json for the next run.
    event_id = state.get("e2e_event_id")
    if event_id:
        checks.attempt("delete e2e event", partial(delete_e2e_event, checks, event_id))
    else:
        checks.skip("delete e2e event", "no e2e_event_id in state.json")

    upstream = state.get("e2e_upstream_realm")
    if upstream:
        checks.attempt(
            "delete upstream realm", partial(delete_upstream_realm, checks, upstream)
        )

    shutil.rmtree(OUT / "pki", ignore_errors=True)
    checks.check("test PKI deleted", not (OUT / "pki").exists(), "")
    checks.attempt("delete test admin", partial(delete_test_admin, checks))
    return checks.finish()


if __name__ == "__main__":
    sys.exit(main())
