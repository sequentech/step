#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# No shipped environment may log GraphQL variables or Action webhook bodies:
# one unwrap action carries a transfer password. Match the log-type tokens
# outside comment lines, including lists split over lines or shell expansions.

set -uo pipefail

LOG_TYPES="(query-log|action-handler-log)"

repo_root=$(git rev-parse --show-toplevel) || exit 2
cd "$repo_root" || exit 2

matches=$(git grep -nIE \
    -e "(^|[^A-Za-z0-9_])${LOG_TYPES}([^A-Za-z0-9_-]|$)" \
    --and --not -e '^[[:space:]]*(#|//)' \
    -- . \
    ":(exclude)scripts/check-deployment-env-templates.sh" \
    ":(exclude)scripts/test-check-deployment-env-templates.sh")
case $? in
    0)
        echo "Do not enable Hasura query or Action webhook body logs in a tracked deployment template:" >&2
        echo "$matches" >&2
        exit 1
        ;;
    1)
        echo "No tracked deployment template enables Hasura query or Action webhook body logs."
        ;;
    *)
        echo "git grep failed" >&2
        exit 2
        ;;
esac
