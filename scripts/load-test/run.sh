#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# The standard load test, one command per step. README.md explains when to run which.
# Every command is printed before it runs.

set -euo pipefail

# Same values in every run, so that runs stay comparable. Changing one makes new runs
# incomparable with the earlier ones: do it here, in a commit of its own.
RAMP=30               # seconds over which a step's voters start
RETURNING=0.4         # share of voters that logged in before, created by `seed`
SEED_CONCURRENCY=400  # high enough to scale Keycloak up before the first voting step
SMOKE_VOTERS=30
WARM_SECONDS=240      # keeps Hasura and harvest busy until they have scaled up
MAX_FAILED=50         # `vote` stops after a step with more failures than this

usage() {
    cat <<'TEXT'
usage: LOADTEST_ENV=environments/<name>.env ./run.sh <step> <run> [...]

<run> is a new name for each load test, e.g. 20260131-db-2xlarge. Steps, in order:

  load machine
    smoke   <run>                   30 voters log in and vote: does everything work?
    prepare <run> [--from <old>]    encrypt the ballots (--from: reuse the areas of an earlier run)
  cluster machine
    check                           is the cluster ready?
    record  <run>                   record the cluster until Ctrl-C; keep it running
  load machine
    seed    <run>                   log in the returning voters; also scales Keycloak up
    warm    <run>                   status queries only; scales Hasura and harvest up
    vote    <run> [<first step>]    the voting steps, one after the other
  AWS machine
    rds     <run> <from> <to>       export the database metrics (UTC, e.g. 2026-01-31T17:00Z)
  load machine
    report  <run> [--timeline]      results of the run
    compare <old run> <new run>     what changed between two runs
TEXT
}

die() {
    echo "error: $*" >&2
    exit 2
}

need() {
    local name
    for name in "$@"; do
        [[ -n "${!name:-}" ]] || die "$name is not set in $LOADTEST_ENV"
    done
}

run() {
    printf '\n+' >&2
    printf ' %q' "$@" >&2
    printf '\n' >&2
    "$@"
}

confirm_target() {
    need LOADTEST_EVENT LOADTEST_EVENT_ID LOADTEST_KEYCLOAK_URL
    local host=${LOADTEST_KEYCLOAK_URL#*://} typed
    host=${host%%/*}
    host=${host%%:*}
    TARGET=(--confirm-host "$host")
    [[ $host != localhost && $host != 127.0.0.1 ]] || return 0
    echo "This sends load to $host, event $LOADTEST_EVENT_ID."
    typed=${LOADTEST_CONFIRM_HOST:-}
    if [[ -z $typed ]]; then
        read -r -p "Type $host to continue: " typed
    fi
    [[ $typed == "$host" ]] || die "not confirmed, nothing was sent"
}

loadtest() {
    run python3 "$HERE/loadtest.py" "$@"
}

ballots() {
    echo "$LOADTEST_EVENT/ballots/$1"
}

prepare_set() {
    local name=$1
    shift
    need LOADTEST_TENANT_ID LOADTEST_GRAPHQL_URL LOADTEST_PORTAL_URL LOADTEST_IDP_ALIAS LOADTEST_IDP_KEY \
        LOADTEST_IDP_CERT KEYCLOAK_ADMIN KEYCLOAK_ADMIN_PASSWORD
    # The run name is also the voters' namespace, so a new run always has new voters.
    loadtest prepare-ballots --saml --event "$LOADTEST_EVENT" --name "$name" --namespace "$name" \
        --event-id "$LOADTEST_EVENT_ID" --tenant-id "$LOADTEST_TENANT_ID" \
        --keycloak-url "$LOADTEST_KEYCLOAK_URL" --graphql-url "$LOADTEST_GRAPHQL_URL" \
        --portal-url "$LOADTEST_PORTAL_URL" --idp-alias "$LOADTEST_IDP_ALIAS" \
        --key "$LOADTEST_IDP_KEY" --cert "$LOADTEST_IDP_CERT" "${TARGET[@]}" "$@"
}

smoke() {
    confirm_target
    prepare_set "$1-smoke" --areas "$SMOKE_VOTERS" --batches 1 --batch-size "$SMOKE_VOTERS"
    loadtest run saml --ballots "$(ballots "$1-smoke")" --batches 0 -c 2 "${TARGET[@]}"
    echo "Smoke test passed: every voter's ballot was accepted."
}

prepare() {
    need LOADTEST_STEPS LOADTEST_BATCH_SIZE
    read -r -a steps <<<"$LOADTEST_STEPS"
    local options=(--batches "${#steps[@]}" --batch-size "$LOADTEST_BATCH_SIZE")
    if [[ ${2:-} == --from ]]; then
        [[ -n ${3:-} ]] || die "--from needs the name of an earlier run"
        options+=(--from-set "$(ballots "$3")")
    elif [[ -n ${2:-} ]]; then
        die "unknown option $2"
    fi
    confirm_target
    prepare_set "$1" "${options[@]}"
}

seed() {
    confirm_target
    loadtest run-login saml --ballots "$(ballots "$1")" --batches all --fraction "$RETURNING" \
        -c "$SEED_CONCURRENCY" --ramp "$RAMP" --max-failed "$MAX_FAILED" "${TARGET[@]}"
}

warm() {
    confirm_target
    loadtest warm saml --ballots "$(ballots "$1-smoke")" --batches 0 -c "$SMOKE_VOTERS" \
        --seconds "$WARM_SECONDS" "${TARGET[@]}"
}

vote() {
    need LOADTEST_STEPS
    local name=$1 first=${2:-1} batch
    read -r -a steps <<<"$LOADTEST_STEPS"
    if [[ ! $first =~ ^[0-9]+$ ]] || ((first < 1 || first > ${#steps[@]})); then
        die "first step must be 1-${#steps[@]}"
    fi
    confirm_target
    for ((batch = first - 1; batch < ${#steps[@]}; batch++)); do
        loadtest run saml --ballots "$(ballots "$name")" --batches "$batch" -c "${steps[batch]}" \
            --ramp "$RAMP" --max-failed "$MAX_FAILED" "${TARGET[@]}" ||
            die "stopped at step $((batch + 1)) of ${#steps[@]} (${steps[batch]} in flight); once the cause is" \
                "clear, \`vote $name <step>\` goes on from a later step"
    done
}

cluster_args() {
    need LOADTEST_KUBE_CONTEXT LOADTEST_KUBE_NAMESPACE
    CLUSTER=(-n "$LOADTEST_KUBE_NAMESPACE" --context "$LOADTEST_KUBE_CONTEXT")
}

check() {
    cluster_args
    run python3 "$HERE/k8smon.py" preflight "${CLUSTER[@]}"
}

record() {
    cluster_args
    need LOADTEST_EVENT
    run python3 "$HERE/k8smon.py" record "${CLUSTER[@]}" --label "$1" --out "$RECORDINGS"
}

rds() {
    need LOADTEST_EVENT LOADTEST_RDS_INSTANCE LOADTEST_AWS_REGION
    local options=(--instance "$LOADTEST_RDS_INSTANCE" --region "$LOADTEST_AWS_REGION")
    [[ -z ${LOADTEST_AWS_PROFILE:-} ]] || options+=(--profile "$LOADTEST_AWS_PROFILE")
    run python3 "$HERE/rds.py" "${options[@]}" --from "$2" --to "$3" --label "$1" --out "$RECORDINGS"
}

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
step=${1:-}
case "$step" in
smoke | record | seed | warm) args=2 ;;
prepare | report) args=2-4 ;;
vote) args=2-3 ;;
compare) args=3 ;;
rds) args=4 ;;
check) args=1 ;;
"" | -h | --help)
    usage
    exit 0
    ;;
*)
    usage >&2
    die "unknown step: $step"
    ;;
esac
(($# >= ${args%-*} && $# <= ${args#*-})) || {
    usage >&2
    exit 2
}
[[ -n ${LOADTEST_ENV:-} ]] || die "set LOADTEST_ENV to your environments/<name>.env"
[[ -r $LOADTEST_ENV ]] || die "$LOADTEST_ENV not found; copy environments/example.env"
if [[ -n ${2:-} && ! $2 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
    die "bad run name: $2"
fi
set -a
# shellcheck source=/dev/null
source "$LOADTEST_ENV"
set +a
RECORDINGS=${LOAD_TEST_EVENTS:-$HERE/data}/${LOADTEST_EVENT:-}/k8s-metrics

case "$step" in
report)
    need LOADTEST_EVENT
    run python3 "$HERE/report.py" show "$(ballots "$2")" "${@:3}"
    ;;
compare)
    need LOADTEST_EVENT
    run python3 "$HERE/report.py" compare "$(ballots "$2")" "$(ballots "$3")"
    ;;
*) "$step" "${@:2}" ;;
esac
