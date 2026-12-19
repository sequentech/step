#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
#
# free_space.sh PHASE PATH...
#
# Prints the free space under each existing PATH. Fails when one has less than
# STEP_E2E_MIN_FREE_GB and warns when one has less than STEP_E2E_WARN_FREE_GB.
set -euo pipefail

phase=$1
shift
minimum=${STEP_E2E_MIN_FREE_GB:-20}
warning=${STEP_E2E_WARN_FREE_GB:-$minimum}
for value in "$minimum" "$warning"; do
    [[ $value =~ ^[0-9]+$ ]] || { echo "Free-space thresholds must be whole GB, got '$value'" >&2; exit 2; }
done
status=0
for path in "$@"; do
    [[ -n $path && -d $path ]] || continue
    kilobytes=$(df -Pk "$path" | awk 'NR == 2 {print $4}')
    free="$((kilobytes / 1024 / 1024)).$((kilobytes * 10 / 1024 / 1024 % 10)) GB"
    echo "Free space for the $phase under $path: $free (fails below $minimum GB, warns below $warning GB)"
    if ((kilobytes < minimum * 1024 * 1024)); then
        echo "Only $free free under $path; the $phase needs $minimum GB (STEP_E2E_MIN_FREE_GB)" >&2
        status=1
    elif ((kilobytes < warning * 1024 * 1024)); then
        message="Only $free free under $path; the $phase may run out below $warning GB (STEP_E2E_WARN_FREE_GB)"
        if [[ -n ${GITHUB_ACTIONS:-} ]]; then echo "::warning::$message"; else echo "Warning: $message" >&2; fi
    fi
done
exit "$status"
