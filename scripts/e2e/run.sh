#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Run the backend E2E journeys on a fresh, isolated compose stack.
#
#   scripts/e2e/run.sh [--suite journeys|robot|all] [--keep] [--skip-images] [--skip-build] [--build-only] [-k PATTERN]
#   scripts/e2e/run.sh --suite battery ARGS...   runs scripts/e2e/run-battery.sh ARGS
#
#   --keep          leave the stack running (tear it down with --down)
#   --down          remove the explicitly named STEP_E2E_PROJECT and its volumes
#   --skip-images   reuse the service images already built
#   --skip-build    reuse the binaries already in STEP_E2E_BIN_DIR
#   --build-only    build the images and binaries, then stop without starting a stack
#   --bootstrap-only prepare services and the administrator for another driver
#   --no-service-logs leave diagnostics to the calling driver instead of copying raw Compose logs
#   --suite         run Python journeys (default), the five-ballot .robot election
#                   (scripts/e2e/robot/plurality.robot, run by step-robot), or both
#   -k PATTERN      run through the last matching journey, including prerequisites
#
# Environment:
#   STEP_ROBOT_ELECTORATE eligible voters for the five-ballot election (default 5)
#   STEP_E2E_BATTERY_STEP_ROBOT  set by scripts/e2e/run-battery.sh, which runs no Python: its
#                          host step-robot holds and checks the project lock (step-robot
#                          project-lock, the lock project_lock.py takes) and the driver's
#                          step-robot bootstraps the stack (step-robot bootstrap)
#   STEP_E2E_BATTERY_LOCK  flock when run-battery.sh --down found no such step-robot and
#                          claimed the project with flock(1) (scripts/e2e/flock-claim.sh)
#   DOCKER                 docker command (default "docker", e.g. "sudo docker")
#   STEP_E2E_PROJECT       compose project name (default unique per invocation)
#   STEP_E2E_OUTPUT_DIR    logs/results (default .cache/backend-e2e/<project>)
#   STEP_E2E_BIN_DIR       binaries (default .cache/backend-e2e/bin)
#   STEP_E2E_IMAGES        space-separated service images to build (default: all the
#                          stack needs; "harvest" is the image the binaries build in)
#   STEP_E2E_COMPOSE_OVERLAY optional existing Compose files, separated by ":",
#                          applied last, in order
#   STEP_E2E_BUILD_CACHE   registry repository for image layer caches (needs a
#                          buildx builder that exports caches, e.g. docker-container);
#                          tags are <image>-<scope>
#   STEP_E2E_BUILD_CACHE_READ  space-separated scopes to import, e.g. branch names
#   STEP_E2E_BUILD_CACHE_WRITE scope to export to; unset reads only
#   STEP_E2E_PORTS=1       also publish Hasura, Keycloak and MinIO on 127.0.0.1
#   STEP_E2E_COVERAGE=1    instrumented binaries (default .cache/backend-e2e/bin-coverage);
#                          after the journeys the services stop and <output>/coverage
#                          gets per-package coverage (scripts/e2e/coverage.py)
#   and the build settings documented in scripts/e2e/build.sh
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
DOCKER=${DOCKER:-docker}
RUNTIME_IMAGE=${STEP_E2E_RUNTIME_IMAGE:-step-backend-e2e-cargo-packages:local}
export STEP_E2E_COVERAGE=${STEP_E2E_COVERAGE:-0}
[[ "$STEP_E2E_COVERAGE" == [01] ]] || { echo 'STEP_E2E_COVERAGE must be 0 or 1' >&2; exit 2; }
coverage=false
[[ "$STEP_E2E_COVERAGE" == 1 ]] && coverage=true
default_bin=$ROOT/.cache/backend-e2e/bin
$coverage && default_bin+=-coverage
export STEP_E2E_BIN_DIR=${STEP_E2E_BIN_DIR:-$default_bin}
DEVCONTAINER=$ROOT/.devcontainer
# Harvest draws monitoring charts with monitoring-renderer: without it every
# widget reports RENDERER_UNAVAILABLE (meta#15612).
SERVICES=(
    devcontainer postgres postgres-keycloak postgres-b4v6 minio configure-minio task-queues-setup
    data-connector-agent graphql-engine keycloak harvest messaging-webhooks windmill beat b4v6
    trustee1 trustee2 localstack configure-localstack monitoring-renderer
)
read -ra IMAGES <<< "${STEP_E2E_IMAGES:-postgres postgres-b4v6 minio configure-minio keycloak harvest monitoring-renderer}"
# Registry references are lowercase; GitHub owner and repository names may not be.
STEP_E2E_BUILD_CACHE=$(printf '%s' "${STEP_E2E_BUILD_CACHE:-}" | tr '[:upper:]' '[:lower:]')
if [[ -n "$STEP_E2E_BUILD_CACHE" && ! "$STEP_E2E_BUILD_CACHE" =~ ^[a-z0-9][a-z0-9.:/_-]*$ ]]; then
    echo 'STEP_E2E_BUILD_CACHE must be a registry repository, e.g. ghcr.io/owner/name' >&2
    exit 2
fi
# Services with an LLVM_PROFILE_FILE in docker-compose-ci-coverage.yml.
INSTRUMENTED=(harvest messaging-webhooks windmill beat b4v6 trustee1 trustee2)

original_args=("$@")
# The configuration battery has its own runner; every other argument goes to it.
battery_args=() battery_suite=false
for ((index = 0; index < $#; index++)); do
    if [[ ${original_args[index]} == --suite && ${original_args[index + 1]:-} == battery ]]; then
        battery_suite=true
        index=$((index + 1))
        continue
    fi
    battery_args+=("${original_args[index]}")
done
if $battery_suite; then
    exec "$ROOT/scripts/e2e/run-battery.sh" ${battery_args[@]+"${battery_args[@]}"}
fi
keep=false images=true build=true build_only=false down_only=false bootstrap_only=false pattern=()
suite=journeys
service_logs=true
while (($#)); do
    case "$1" in
        --keep) keep=true ;;
        --down) down_only=true ;;
        --skip-images) images=false ;;
        --skip-build) build=false ;;
        --build-only) build_only=true ;;
        --bootstrap-only) bootstrap_only=true ;;
        --no-service-logs) service_logs=false ;;
        --suite)
            case "${2:-}" in
                journeys|robot|all) suite=$2; shift ;;
                *) echo '--suite requires journeys, robot, all or battery' >&2; exit 2 ;;
            esac ;;
        -k)
            [[ $# -ge 2 && -n "$2" ]] || { echo '-k requires a pattern' >&2; exit 2; }
            pattern=(-k "$2"); shift ;;
        -h | --help) sed -n '5,/^set -/{ /^#/p; }' "$0"; exit 0 ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
if [[ "$suite" == robot && ${#pattern[@]} -gt 0 ]]; then
    echo '-k selects Python journeys; use --suite robot without -k' >&2
    exit 2
fi

# Resolve caller-relative overrides before builds, ownership checks or cleanup.
overlays=()
if [[ -n "${STEP_E2E_COMPOSE_OVERLAY:-}" ]]; then
    IFS=: read -r -a named <<< "$STEP_E2E_COMPOSE_OVERLAY"
    for overlay in "${named[@]}"; do
        [[ -f "$overlay" && -r "$overlay" ]] || {
            echo 'STEP_E2E_COMPOSE_OVERLAY must name existing readable files, separated by ":"' >&2
            exit 2
        }
        overlays+=("$(cd -- "$(dirname -- "$overlay")" && pwd)/$(basename -- "$overlay")")
    done
    STEP_E2E_COMPOSE_OVERLAY=$(IFS=:; echo "${overlays[*]}")
    export STEP_E2E_COMPOSE_OVERLAY
fi

if $coverage && $keep; then
    echo 'Services write complete coverage profiles only when they stop; drop --keep' >&2
    exit 2
fi
if $down_only && [[ -z "${STEP_E2E_PROJECT:-}" ]]; then
    echo '--down requires an explicit STEP_E2E_PROJECT; no stack was removed' >&2
    exit 2
fi
PROJECT=${STEP_E2E_PROJECT:-step-e2e-$(id -u)-$$-$RANDOM}
[[ "$PROJECT" =~ ^[a-z0-9][a-z0-9_-]*$ ]] || { echo "Invalid Compose project: $PROJECT" >&2; exit 2; }
# The inherited descriptor also lets the UI wrapper retain this claim through
# browser execution and cleanup. Inspection, builds and explicit --down all lock.
export STEP_E2E_PROJECT=$PROJECT
if [[ -n ${STEP_E2E_BATTERY_STEP_ROBOT:-} ]]; then
    project_lock=("$STEP_E2E_BATTERY_STEP_ROBOT" project-lock)
elif [[ ${STEP_E2E_BATTERY_LOCK:-} == flock ]]; then
    # run-battery.sh --down on a host without a step-robot that has project-lock: it claimed
    # the project with flock(1), and this process must have inherited that claim.
    . "$ROOT/scripts/e2e/flock-claim.sh"
    flock_check "$PROJECT" || { echo "run-battery.sh's claim of $PROJECT is not inherited" >&2; exit 1; }
    project_lock=()
else
    project_lock=(python3 "$ROOT/scripts/e2e/project_lock.py")
fi
if ((${#project_lock[@]})) && ! "${project_lock[@]}" --check "$PROJECT"; then
    exec "${project_lock[@]}" "$PROJECT" "$ROOT/scripts/e2e/run.sh" ${original_args[@]+"${original_args[@]}"}
fi
OUTPUT=${STEP_E2E_OUTPUT_DIR:-$ROOT/.cache/backend-e2e/$PROJECT}
# The UI wrapper supplies a fresh token to recognize this invocation's claim,
# even if its caller selected an output directory containing old run markers.
RUN_TOKEN=${STEP_E2E_RUN_TOKEN:-$$-$RANDOM-$RANDOM}
[[ "$RUN_TOKEN" =~ ^[a-zA-Z0-9_-]+$ ]] || { echo 'Invalid run token' >&2; exit 2; }
# Written just before compose up: CI uploads results only if this run got there.
STARTED_MARKER=.compose-started
$down_only || rm -f "$OUTPUT/$STARTED_MARKER"

assert_unused_project() {
    local resources kind
    resources=$($DOCKER ps --all --quiet --filter "label=com.docker.compose.project=$PROJECT") || return
    if [[ -n "$resources" ]]; then
        echo "Project $PROJECT already has containers; choose another STEP_E2E_PROJECT" >&2
        return 1
    fi
    for kind in network volume; do
        resources=$($DOCKER "$kind" ls --quiet --filter "label=com.docker.compose.project=$PROJECT") || return
        if [[ -n "$resources" ]]; then
            echo "Project $PROJECT already has ${kind}s; choose another STEP_E2E_PROJECT" >&2
            return 1
        fi
    done
}
$down_only || assert_unused_project

mkdir -p "$OUTPUT/logs" "$STEP_E2E_BIN_DIR"
OUTPUT=$(cd -- "$OUTPUT" && pwd)
export STEP_E2E_OUTPUT_DIR=$OUTPUT
STEP_E2E_BIN_DIR=$(cd -- "$STEP_E2E_BIN_DIR" && pwd)
OWNERSHIP_FILE=$OUTPUT/.owned-$RUN_TOKEN
# The base compose file reads .devcontainer/.env; never replace a developer's own.
[[ -f "$DEVCONTAINER/.env" ]] || cp "$DEVCONTAINER/.env.development" "$DEVCONTAINER/.env"
cat > "$OUTPUT/compose.env" <<EOF
STEP_E2E_BIN_DIR=$STEP_E2E_BIN_DIR
STEP_E2E_OUTPUT_DIR=$OUTPUT
STEP_E2E_UID=$(id -u)
STEP_E2E_GID=$(id -g)
EOF

files=(-f "$DEVCONTAINER/docker-compose.yml" -f "$DEVCONTAINER/docker-compose-ci.yml")
[[ "${STEP_E2E_PORTS:-}" == 1 ]] && files+=(-f "$DEVCONTAINER/docker-compose-ci-ports.yml")
$coverage && files+=(-f "$DEVCONTAINER/docker-compose-ci-coverage.yml")
for overlay in ${overlays[@]+"${overlays[@]}"}; do files+=(-f "$overlay"); done
compose() {
    $DOCKER compose --project-name "$PROJECT" \
        --env-file "$DEVCONTAINER/.env.development" --env-file "$OUTPUT/compose.env" \
        --profile full --profile e2e "${files[@]}" "$@"
}

# A Compose overlay importing, and optionally exporting, each image's layer cache.
build_cache_overlay() {
    local service scope overlay=$OUTPUT/build-cache.yml
    {
        printf 'services:\n'
        for service in "${IMAGES[@]}"; do
            printf '  %s:\n    build:\n' "$service"
            if [[ -n "${STEP_E2E_BUILD_CACHE_READ:-}" ]]; then
                printf '      cache_from:\n'
                for scope in $STEP_E2E_BUILD_CACHE_READ; do
                    printf '        - type=registry,ref=%s:%s-%s\n' \
                        "$STEP_E2E_BUILD_CACHE" "$service" "${scope//[^A-Za-z0-9_.-]/-}"
                done
            fi
            if [[ -n "${STEP_E2E_BUILD_CACHE_WRITE:-}" ]]; then
                scope=$STEP_E2E_BUILD_CACHE_WRITE
                # A failed export only costs the next run its cache.
                printf '      cache_to:\n        - type=registry,ref=%s:%s-%s,mode=max,ignore-error=true\n' \
                    "$STEP_E2E_BUILD_CACHE" "$service" "${scope//[^A-Za-z0-9_.-]/-}"
            fi
        done
    } > "$overlay"
    printf '%s\n' "$overlay"
}

collect_logs() {
    $service_logs || return 0
    compose ps --all > "$OUTPUT/logs/services.txt" 2>&1 || true
    for service in "${SERVICES[@]}"; do
        compose logs --no-color --timestamps "$service" > "$OUTPUT/logs/$service.log" 2>&1 || true
    done
}

# The toolchain that built the binaries, plus its llvm-tools, merges the profiles.
coverage_report() {
    $DOCKER run --rm \
        --volume "$ROOT:/workspaces/step:ro" \
        --volume "$STEP_E2E_BIN_DIR:/opt/step-e2e/bin:ro" \
        --volume "$OUTPUT/coverage:/coverage" \
        --workdir /workspaces/step/packages \
        --env OUT_UID="$(id -u)" \
        --env OUT_GID="$(id -g)" \
        "$RUNTIME_IMAGE" bash -euo pipefail -c '
            trap "chown -R \"\$OUT_UID:\$OUT_GID\" /coverage" EXIT
            rustup component add llvm-tools > /coverage/llvm-tools.log 2>&1 ||
                { cat /coverage/llvm-tools.log >&2; exit 1; }
            python3 /workspaces/step/scripts/e2e/coverage.py /coverage /opt/step-e2e/bin
        '
}

teardown() {
    # A configuration Compose cannot read (an overlay's required variable unset) makes down
    # fall back to the project named in .devcontainer/.env and remove that stack's volumes.
    if ! compose config --quiet > "$OUTPUT/logs/down.log" 2>&1; then
        echo "Compose cannot read the configuration of $PROJECT (see $OUTPUT/logs/down.log); nothing was removed" >&2
        return 1
    fi
    compose down --volumes --remove-orphans --timeout 20 > "$OUTPUT/logs/down.log" 2>&1 || return
    rm -f "$OWNERSHIP_FILE"
}

if $down_only; then
    teardown || exit 1
    exit 0
fi

started=$SECONDS
phase() { printf '\n==> %s (%ss)\n' "$1" "$((SECONDS - started))"; }

if $images; then
    phase "Building service images"
    # Only build settings: later Compose calls can keep the overlay.
    [[ -n "${STEP_E2E_BUILD_CACHE:-}" ]] && files+=(-f "$(build_cache_overlay)")
    compose build "${IMAGES[@]}"
fi
if $build; then
    phase "Building backend binaries"
    STEP_E2E_SUITE=$suite STEP_E2E_RUNTIME_IMAGE=$RUNTIME_IMAGE DOCKER=$DOCKER "$ROOT/scripts/e2e/build.sh"
fi
if $build_only; then
    phase "Build complete"
    exit 0
fi

# Builds may take several minutes: check again immediately before taking ownership.
assert_unused_project
printf '%s\n' "$PROJECT" > "$OWNERSHIP_FILE"
status=1
trap 'collect_logs; $keep || teardown || true' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if $coverage; then
    # A reused output directory must not merge an earlier run's profiles.
    rm -rf "$OUTPUT/coverage"
    mkdir -p "$OUTPUT/coverage/profiles" "$OUTPUT/coverage/profdata"
fi
phase "Starting project $PROJECT; logs in $OUTPUT"
printf '%s\n' "$PROJECT" > "$OUTPUT/$STARTED_MARKER"
# Hasura's start, without its raw log: for each of its warning and error lines, and each
# migrations step it reports, only the level, the log type, the kind and the error code and
# message, cut to 160 characters and counted when repeated.
hasura_startup() {
    local id
    id=$(compose ps --all --quiet graphql-engine 2>/dev/null | head -n 1) || id=''
    [[ $id =~ ^[[:xdigit:]]{12,64}$ ]] || { echo 'hasura-startup unavailable'; return 0; }
    command -v jq > /dev/null || { echo 'hasura-startup unavailable (no jq)'; return 0; }
    $DOCKER logs "$id" 2>&1 | jq -Rr '
        fromjson? | select(type == "object")
        | select(.level == "warn" or .level == "error"
            or ((.detail.kind? // "") | tostring | startswith("migrations")))
        | [ (.level // "-"), (.type // "-"), ((.detail.kind? // "-") | tostring),
            ((.detail.info.code? // .code? // "-") | tostring),
            ((.detail.info.error? // .error? // (.detail.info? | strings)
                // (.detail.message? | objects | .message?)
                // (.detail.message? | strings | fromjson? | .message?) // "-") | tostring) ]
        | map(gsub("[^A-Za-z0-9 ._:/()=,-]"; " ") | .[0:160]) | join(" ")' \
        | uniq -c | tail -n 40 | sed 's/^ */hasura-startup /'
}
# Hasura restarts on its own (restart: always), and a start that kept restarting it while the
# rest of the stack came up healthy made compose give up on it: when it is the only service not
# ready, it is waited for once more, and its start is said, before the run fails.
unready_services() {
    compose ps --all --format '{{.Service}}\t{{.State}}\t{{.Health}}\t{{.ExitCode}}' 2>/dev/null |
        awk -F '\t' '!(($2 == "running" && ($3 == "" || $3 == "healthy")) || ($2 == "exited" && $4 == 0)) { print $1 }'
}
# A failed start keeps compose's own exit status, whether or not Hasura is given a second wait.
stack_status=0
compose up --detach --wait --wait-timeout 900 "${SERVICES[@]}" || stack_status=$?
if ((stack_status != 0)); then
    [[ $(unready_services) == graphql-engine ]] || exit "$stack_status"
    echo 'Hasura alone was not ready when the stack started; waiting for it once more.' >&2
    hasura_startup >&2 || true
    stack_status=0
    compose up --detach --wait --wait-timeout 300 graphql-engine || stack_status=$?
    if ((stack_status != 0)); then
        hasura_startup >&2 || true
        exit "$stack_status"
    fi
fi

phase "Waiting for the super tenant"
# Exit status 3: the tenant's keys are published but Hasura still rejects its tokens.
bootstrap() {
    if [[ -n ${STEP_E2E_BATTERY_STEP_ROBOT:-} ]]; then
        compose run --rm --no-deps --entrypoint /opt/step-e2e/bin/step-robot driver bootstrap
    else
        compose run --rm --no-deps driver bootstrap
    fi
}
set +e
bootstrap
bootstrapped=$?
set -e
if ((bootstrapped == 3)); then
    phase "Restarting Hasura to reload the JWKS"
    compose restart graphql-engine
    compose up --detach --wait --wait-timeout 300 graphql-engine
    bootstrap
elif ((bootstrapped != 0)); then
    exit "$bootstrapped"
fi

if $bootstrap_only; then
    phase "Bootstrap complete"
    exit 0
fi

# step-robot runs the .robot election without Robot Framework or Python. The tally
# benchmark in the same file needs the battery's benchmark overlay: run-battery.sh runs it.
run_robot() {
    [[ -x "$STEP_E2E_BIN_DIR/step-robot" ]] || {
        echo "Missing $STEP_E2E_BIN_DIR/step-robot; build the binaries (without --skip-build)." >&2
        return 1
    }
    compose run --rm --no-deps --entrypoint /opt/step-e2e/bin/step-robot driver \
        --outputdir /out/robot --explorer /out/robot/explorer \
        --variable "ELECTORATE:${STEP_ROBOT_ELECTORATE:-5}" --exclude benchmark \
        scripts/e2e/robot/plurality.robot
}

status=0
if [[ "$suite" != journeys ]]; then
    phase "Running the .robot election with step-robot"
    run_robot || status=$?
fi
if [[ "$suite" != robot ]]; then
    phase "Running the journeys"
    compose run --rm --no-deps driver test ${pattern[@]+"${pattern[@]}"} || status=$?
fi
if $coverage; then
    phase "Stopping the services so they write their coverage profiles"
    reported=0
    compose stop --timeout 120 "${INSTRUMENTED[@]}" || reported=$?
    compose ps --all --format json > "$OUTPUT/coverage/services.json" || true
    phase "Merging coverage profiles"
    coverage_report || reported=$?
    ((status)) || status=$reported
fi
phase "Finished with status $status; logs in $OUTPUT"
exit "$status"
