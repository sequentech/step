#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

"""Deletes what the e2e scripts created: the e2e election event (its realm, voters, IdPs and flows
go with it and its CA rows cascade), the upstream realm, the test PKI and the test admin.
"""

import shutil
import sys

from common import (
    OUT,
    Checks,
    data,
    delete_election_event,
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
        deleted = True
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


def main() -> int:
    state = load_state()
    checks = Checks()
    event_id = state.get("e2e_event_id")
    if event_id:
        try:
            delete_e2e_event(checks, event_id)
        except (RuntimeError, OSError, ValueError) as error:
            # Keep the event in state.json for the next run and clean up the rest.
            checks.check("delete e2e event", False, str(error))
    else:
        checks.skip("delete e2e event", "no e2e_event_id in state.json")

    upstream = state.get("e2e_upstream_realm")
    if upstream:
        # 404: already deleted, or never created.
        status = keycloak("DELETE", f"/{upstream}").status
        if checks.check(
            "delete upstream realm", status in (204, 404), f"HTTP {status}"
        ):
            forget_state("e2e_upstream_realm")

    shutil.rmtree(OUT / "pki", ignore_errors=True)
    checks.check("test PKI deleted", not (OUT / "pki").exists(), "")
    delete_test_admin(checks)
    return checks.finish()


if __name__ == "__main__":
    sys.exit(main())
