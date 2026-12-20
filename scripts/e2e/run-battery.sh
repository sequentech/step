#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Run the election configuration battery on one isolated backend E2E stack.
#
#   scripts/e2e/run-battery.sh [--lanes core,plurality,stack,browser] [--paths DIR|SUITE.robot,...]
#       [--include TAG] [--exclude TAG] [--test NAME] [--seed N] [--nightly] [--keep]
#       [--skip-images] [--skip-build] [--build-only] [--save-images DIR] [--load-images DIR]
#       [--dry-run-only] | --down
#   scripts/e2e/run.sh --suite battery ARGS...   (the same)
#
#   --lanes         lanes to run, comma-separated without spaces (default all four); core
#                   needs only the native tools
#   --paths         battery directories or suite files under scripts/e2e/robot/battery
#   --include, --exclude, --test  Robot filters, applied inside each lane's own tag
#   --seed          seed of the seeded background suites and random elections
#                   (default STEP_ROBOT_BACKGROUND_SEED, else 1)
#   --nightly       every browser combination, not only those tagged pr
#   --keep          leave the stack running; remove it with STEP_E2E_PROJECT=... --down
#   --skip-images   reuse the service and portal images already built or loaded
#   --skip-build    reuse the binaries and battery tools already in STEP_E2E_BIN_DIR
#   --build-only    build what the selected lanes need, then stop without a stack
#   --save-images   write the stack's (and the portals') images as archives to DIR
#   --load-images   load archives written by --save-images; implies --skip-images
#   --dry-run-only  Robot dry run, harness check and coverage report; no Docker
#
# The stack is OVCS's own: scripts/e2e/run.sh --keep --bootstrap-only starts it (its
# services, native trustees and B4) under this run's project lock and ownership token, and
# scripts/e2e/run.sh --down removes it. No Python runs: step-robot project-lock holds the
# lock (run.sh checks it with the same step-robot, STEP_E2E_BATTERY_STEP_ROBOT) and the
# driver's step-robot bootstrap prepares the tenant, the administrator and the trustees.
# The browser lane adds .devcontainer/docker-compose-robot-portal.yml.
#
# Signing-key freshness: the published keys' Cache-Control is AWS_S3_JWKS_CACHE_POLICY
# (.devcontainer/.env.development, max-age=1); an operator's exported value wins.
#
# Environment, besides scripts/e2e/run.sh's and scripts/e2e/build.sh's:
#   STEP_E2E_PRODUCT           ovcs or release-10.1 (default: scripts/e2e/product); every lane
#                              excludes the cases tagged product:<the other product>
#   STEP_E2E_STEP_ROBOT        the host's step-robot, which runs the harness tools (selection,
#                              dry runs, checks, image plans, reports) and holds the project
#                              lock; it must have project-lock. Default: for --down, the one
#                              the kept run recorded, if it is the user's own and in this
#                              checkout's bin or cargo target directory; with --skip-build or
#                              --down, STEP_E2E_BIN_DIR/step-robot if it runs on this host and
#                              has project-lock; else this checkout's, built with cargo. --down
#                              builds nothing: with none of them it claims the project with
#                              flock(1) instead (scripts/e2e/flock-claim.sh) and removes the
#                              stack all the same, or, without flock(1), says how to remove
#                              it by hand
#   STEP_E2E_BATTERY_COVERAGE  report (default) or strict
#   STEP_E2E_IMAGE_TAG         tag of the portal images: local (default), a name, or tree
#                              (HEAD plus a digest of uncommitted changes)
#   STEP_E2E_LANE_MINUTES      per-lane budget; past it the lane's runner is interrupted and
#                              the lane fails (STEP_E2E_LANE_SECONDS, in seconds, takes
#                              precedence: the script's tests use it)
#   STEP_E2E_SCOPE             full when the run is one shard of a full CI run
#   STEP_E2E_SHARD, STEP_E2E_PLAN  the CI shard this run is, and a full run's plan
#                              (shard=lanes ...): the Explorer's diff reads a lane as whole
#                              only when a report holds every shard the plan gave it
#   STEP_E2E_MEMORY_SAMPLE_SECONDS  how often the plurality lane samples the services' memory
#                              (default 1; scripts/e2e/sample-memory.sh)
#   STEP_E2E_REQUIRE_TOOLS     1 (as CI sets): a benchmark case without CPU samples to say
#                              whether the stack was idle fails instead of calibrating anyway
#   STEP_E2E_MIN_FREE_GB, STEP_E2E_WARN_FREE_GB  free-space gate (scripts/e2e/free_space.sh)
#   STEP_ROBOT_RANDOM_EXTRA_SEEDS  random elections the core lane adds, derived from the seed (default 0)
#   STEP_ROBOT_RANDOM_STACK_SEEDS  random elections the stack case runs, the seed's first (default 1)
#   STEP_E2E_COMMIT            the commit the Explorer records (default: git rev-parse HEAD; CI
#                              names a pull request's head, not its merge commit)
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$ROOT"
DOCKER=${DOCKER:-docker}
original=("$@")
keep=false down=false images=true build=true dry_only=false nightly=false build_only=false
save_images='' load_images=''
lanes=core,plurality,stack,browser
each_lane=()
filters=() includes=() chosen=() paths='' seed=''
while (($#)); do
    case "$1" in
        --suite) [[ ${2:-} == battery ]] || { echo 'run-battery.sh runs only --suite battery' >&2; exit 2; }; shift ;;
        --lanes) lanes=${2:?--lanes needs a list}; each_lane=(--each-lane); shift ;;
        --paths) paths=${2:?--paths needs battery directories}; shift ;;
        --include) includes+=("${2:?--include needs a tag}"); chosen+=(--include "$2"); shift ;;
        --exclude) filters+=(--exclude "${2:?--exclude needs a tag}"); shift ;;
        --test) filters+=(--test "${2:?--test needs a name}"); chosen+=(--test "$2"); shift ;;
        --seed) seed=${2:?--seed needs a number}; shift ;;
        --nightly) nightly=true ;;
        --dry-run-only) dry_only=true ;;
        --build-only) build_only=true ;;
        --keep) keep=true ;;
        --down) down=true ;;
        --skip-images) images=false ;;
        --skip-build) build=false ;;
        --save-images) save_images=${2:?--save-images needs a directory}; shift ;;
        --load-images) load_images=${2:?--load-images needs a directory}; images=false; shift ;;
        -h|--help) sed -n '5,/^set -/{ /^#/p; }' "$0"; exit 0 ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
# Each comma-separated name must be a lane as written: selected() and step-robot select match
# names exactly, so "core, stack" would otherwise run core alone, and read stops at a newline,
# so "core<newline>stack" would drop stack: only lowercase names, digits, dashes and commas.
if [[ $lanes == *[^a-z0-9,-]* ]]; then
    echo "--lanes takes lane names separated by commas, without spaces: '$lanes'" >&2
    exit 2
fi
IFS=, read -r -a lane_names <<< "$lanes"
for lane in ${lane_names[@]+"${lane_names[@]}"}; do
    case "$lane" in
        core|plurality|stack|browser|'') ;;
        *) echo "Unknown lane: '$lane' (--lanes takes lane names separated by commas, without spaces)" >&2; exit 2 ;;
    esac
done
# --lanes , names no lane: nothing would run, and a run that runs nothing must not pass.
[[ -n ${lanes//,/} ]] || { echo "--lanes $lanes names no lane" >&2; exit 2; }
selected() { [[ ",$lanes," == *",$1,"* ]]; }
stack_lanes=false
for lane in plurality stack browser; do if selected "$lane"; then stack_lanes=true; fi; done
battery=scripts/e2e/robot/battery
# The battery directories or suite files the core, stack and browser lanes run, for CI shards.
targets=("$battery")
if [[ -n $paths ]]; then
    targets=()
    for path in ${paths//,/ }; do
        [[ $path != *..* && ( -d $battery/$path || ( -f $battery/$path && $path == *.robot ) ) ]] ||
            { echo "No battery directory or suite $path" >&2; exit 2; }
        targets+=("$battery/$path")
    done
fi
coverage_mode=${STEP_E2E_BATTERY_COVERAGE:-report}
case "$coverage_mode" in report|strict) ;; *) echo 'STEP_E2E_BATTERY_COVERAGE must be report or strict' >&2; exit 2 ;; esac
# Whether the stack has the test voter credential issuer: a property of the installation, so
# the cases that need the other answer are left out (tags needs-credential-issuer and
# needs-no-credential-issuer). CI sets it per shard from scripts/e2e/battery-shards.json.
credential_issuer=${STEP_E2E_CREDENTIAL_ISSUER:-none}
case "$credential_issuer" in
    none) filters+=(--exclude needs-credential-issuer) ;;
    test) filters+=(--exclude needs-no-credential-issuer) ;;
    *) echo 'STEP_E2E_CREDENTIAL_ISSUER must be none or test' >&2; exit 2 ;;
esac
# --down removes the project it is named, and nothing runs before that name is checked: not
# even the step-robot the kept run recorded.
if $down && [[ -z ${STEP_E2E_PROJECT:-} ]]; then
    echo '--down requires an explicit STEP_E2E_PROJECT; no stack was removed' >&2
    exit 2
fi
if $down && ! [[ $STEP_E2E_PROJECT =~ ^[a-z0-9][a-z0-9_-]*$ ]]; then
    echo "Invalid Compose project: $STEP_E2E_PROJECT" >&2
    exit 2
fi
# Whether $1 runs on this host and has project-lock: without arguments it prints its usage and
# exits 2; a step-robot built before it took the word for a suite path (exit 252).
has_project_lock() {
    local status=0
    [[ -n $1 && -x $1 ]] || return 1
    "$1" project-lock < /dev/null > /dev/null 2>&1 || status=$?
    ((status == 2))
}
# The step-robot the kept run recorded in the file $1, printed if --down may run it. The record
# lies in the run's output directory, which another process (a container's) may write, so the
# path it names is run only when the record and that file are the user's own and not links,
# and the file lies in one of this checkout's step-robot directories: STEP_E2E_BIN_DIR, the
# default bin directory or the cargo target's debug directory.
recorded_step_robot() {
    local record=$1 path directory output allowed target=${CARGO_TARGET_DIR:-target}
    [[ -f $record ]] || return 0
    [[ $target == /* ]] || target=$ROOT/packages/$target
    path=$(< "$record")
    if [[ -L $record || ! -O $record || $path != /* || ! -f $path || -L $path || ! -O $path ]]; then
        echo "Not using the step-robot recorded in $record: the record and the file it names must be the user's own, absolute and not links" >&2
        return 0
    fi
    directory=$(cd -P -- "$(dirname -- "$path")" 2> /dev/null && pwd -P) || return 0
    # The output directory holds the record and is the driver's to write: nothing in it is
    # run, whatever it is named (a project called bin has the bin directory as its output).
    output=$(cd -P -- "$(dirname -- "$record")" 2> /dev/null && pwd -P) || return 0
    if [[ $directory == "$output" || $directory == "$output"/* ]]; then
        echo "Not using the step-robot recorded in $record: $path is in the run's output directory" >&2
        return 0
    fi
    for allowed in "${STEP_E2E_BIN_DIR:-}" "$ROOT/.cache/backend-e2e/bin" "$target/debug" "$ROOT/packages/target/debug"; do
        [[ -n $allowed && -d $allowed ]] || continue
        if [[ $directory == "$(cd -P -- "$allowed" && pwd -P)" ]]; then
            printf '%s\n' "$directory/$(basename -- "$path")"
            return 0
        fi
    done
    echo "Not using the step-robot recorded in $record: $path is not in this checkout's bin or cargo target directory" >&2
}
# The host's step-robot runs the harness tools and holds the project lock: STEP_E2E_STEP_ROBOT;
# for --down, the one the kept run recorded (recorded_step_robot); with --skip-build or --down,
# the one in STEP_E2E_BIN_DIR; else this checkout's, built here with cargo. Each must run here and
# have project-lock. --down builds nothing: with none of them it leaves STEP_ROBOT empty when
# flock(1) is at hand, to claim the project with flock(1) instead, as removing the stack needs
# only Docker, and otherwise says what is missing and how to remove the stack by hand.
step_robot_tools() {
    local recorded='' candidate target bin=${STEP_E2E_BIN_DIR:-$ROOT/.cache/backend-e2e/bin}
    STEP_ROBOT=''
    if [[ -n ${STEP_E2E_STEP_ROBOT:-} ]]; then
        if has_project_lock "$STEP_E2E_STEP_ROBOT"; then
            STEP_ROBOT=$STEP_E2E_STEP_ROBOT
        elif $down; then
            echo "Not using $STEP_E2E_STEP_ROBOT: it does not run here or has no project-lock" >&2
        else
            echo "STEP_E2E_STEP_ROBOT=$STEP_E2E_STEP_ROBOT does not run here or has no project-lock; rebuild it" >&2
            exit 2
        fi
    fi
    if [[ -z $STEP_ROBOT ]] && $down; then
        recorded=$(recorded_step_robot \
            "${STEP_E2E_OUTPUT_DIR:-$ROOT/.cache/backend-e2e/$STEP_E2E_PROJECT}/.battery-step-robot")
    fi
    if [[ -z $STEP_ROBOT ]] && { ! $build || $down; }; then
        for candidate in "$recorded" "$bin/step-robot"; do
            if has_project_lock "$candidate"; then STEP_ROBOT=$candidate; break; fi
        done
    fi
    if [[ -z $STEP_ROBOT ]] && $down; then
        command -v flock > /dev/null 2>&1 && return 0
        printf '%s\n' "--down builds nothing, and found no step-robot with project-lock (STEP_E2E_STEP_ROBOT, the kept run's record, $bin/step-robot) and no flock(1) to claim $STEP_E2E_PROJECT with." \
            'Set STEP_E2E_STEP_ROBOT to a built step-robot or install flock(1) (util-linux), or, once no run uses the project, remove its stack by hand:' \
            "  docker compose --project-name $STEP_E2E_PROJECT down --volumes --remove-orphans" \
            "  rm -f ${STEP_E2E_OUTPUT_DIR:-$ROOT/.cache/backend-e2e/$STEP_E2E_PROJECT}/.battery-run" >&2
        exit 2
    fi
    if [[ -z $STEP_ROBOT ]]; then
        echo 'Building step-robot for the harness tools (STEP_E2E_STEP_ROBOT names a built one)' >&2
        (cd packages && cargo build --locked --quiet -p step-robot) ||
            { echo 'Could not build step-robot; set STEP_E2E_STEP_ROBOT to a built one' >&2; exit 2; }
        target=${CARGO_TARGET_DIR:-target}
        [[ $target == /* ]] || target=$ROOT/packages/$target
        STEP_ROBOT=$target/debug/step-robot
        has_project_lock "$STEP_ROBOT" || { echo "No step-robot with project-lock at $STEP_ROBOT" >&2; exit 2; }
    fi
    # Absolute, for the kept run's record.
    STEP_ROBOT=$(cd -- "$(dirname -- "$STEP_ROBOT")" && pwd)/$(basename -- "$STEP_ROBOT")
}
# --down needs it too: it holds the project lock.
step_robot_tools
# The product line this branch tests: scripts/e2e/product (ovcs or release-10.1), unless
# STEP_E2E_PRODUCT names it. Every lane leaves out the cases only the other product supports
# (tag product:<other>), and the driver's libraries read the same value.
if ! $down; then
    product=$("$STEP_ROBOT" product) && product_exclusion=$("$STEP_ROBOT" product --exclude) &&
        [[ -n $product && -n $product_exclusion ]] ||
        { echo 'STEP_E2E_PRODUCT or scripts/e2e/product must name ovcs or release-10.1' >&2; exit 2; }
    export STEP_E2E_PRODUCT=$product
    filters+=(--exclude "$product_exclusion")
fi
if [[ ${STEP_E2E_COVERAGE:-0} != 0 ]]; then
    echo 'The battery keeps its stack between lanes: run it without STEP_E2E_COVERAGE' >&2
    exit 2
fi

lane_filters() {
    local tag=$1 include filter
    if ((${#includes[@]})); then
        for include in "${includes[@]}"; do printf '%s\n' --include "${tag}AND${include}"; done
    else
        printf '%s\n' --include "$tag"
    fi
    for filter in ${filters[@]+"${filters[@]}"}; do printf '%s\n' "$filter"; done
}
# The Robot arguments of one lane, one per line: the same for its dry run and its real run.
lane_args() {
    local include filter target
    case "$1" in
        core) printf '%s\n' --name 'Core lane'; lane_filters lane-core ;;
        plurality)
            for filter in ${filters[@]+"${filters[@]}"}; do printf '%s\n' "$filter"; done
            for include in ${includes[@]+"${includes[@]}"}; do printf '%s\n' --include "$include"; done
            printf '%s\n' --variable "ELECTORATE:${STEP_ROBOT_ELECTORATE:-5}" \
                --metadata "Electorate:${STEP_ROBOT_ELECTORATE:-5}" scripts/e2e/robot/plurality.robot
            return ;;
        stack) printf '%s\n' --name 'Stack lane'; lane_filters lane-stack ;;
        browser)
            printf '%s\n' --name 'Browser lane'
            if $nightly; then lane_filters lane-browser; else lane_filters 'lane-browserANDpr'; fi ;;
    esac
    for target in "${targets[@]}"; do printf '%s\n' "$target"; done
}
# A selection that chooses no case in any lane that ran fails the run, filtered or not; with
# --lanes, each lane it names must select a case.
check_selection() {
    "$STEP_ROBOT" select --require ${each_lane[@]+"${each_lane[@]}"} --lanes "$lanes" ${paths:+--paths "$paths"} \
        ${chosen[@]+"${chosen[@]}"} "${targets[@]/#/--target=}" --target=scripts/e2e/robot/plurality.robot "$@"
}

# Dry-run every selected lane with its own selection, check the harness, and fail a selection
# that chooses no case.
# Runs before any build or Docker call.
dry_lanes() {
    local dry status=0 lane arg args
    dry=$(mktemp -d)
    for lane in core plurality stack browser; do
        selected "$lane" || continue
        args=()
        while IFS= read -r arg; do args+=("$arg"); done <<< "$(lane_args "$lane")"
        "$STEP_ROBOT" --dryrun --output "$dry/$lane.xml" --log NONE --report NONE --runemptysuite \
            "${args[@]}" || status=1
    done
    "$STEP_ROBOT" check-harness || status=1
    check_selection "$dry"/*.xml || status=1
    rm -rf -- "$dry"
    return "$status"
}

if $dry_only; then
    status=0
    dry_lanes || status=1
    dry_report="${STEP_E2E_OUTPUT_DIR:-$ROOT/.cache/backend-e2e/battery-dry-run}/coverage"
    "$STEP_ROBOT" coverage --report-only --report-dir "$dry_report" || status=1
    # Catch report collisions before building or starting any of the stacks.
    "$STEP_ROBOT" scan-artifacts "$dry_report" || status=1
    exit "$status"
fi

export STEP_E2E_PROJECT=${STEP_E2E_PROJECT:-step-e2e-battery-$(id -u)-$$-$RANDOM}
[[ $STEP_E2E_PROJECT =~ ^[a-z0-9][a-z0-9_-]*$ ]] || { echo "Invalid Compose project: $STEP_E2E_PROJECT" >&2; exit 2; }
# Hold the claim through the stack start, every lane and the cleanup; run.sh inherits it and
# checks it with the same step-robot. Every process the run starts inherits the descriptor, the
# memory sampler and the lane watchdog included: while one of them outlives a killed run it may
# still act on the project, so the project stays claimed until it ends.
if [[ -n $STEP_ROBOT ]]; then
    if ! "$STEP_ROBOT" project-lock --check "$STEP_E2E_PROJECT"; then
        exec "$STEP_ROBOT" project-lock "$STEP_E2E_PROJECT" -- "$ROOT/scripts/e2e/run-battery.sh" \
            ${original[@]+"${original[@]}"}
    fi
    export STEP_E2E_BATTERY_STEP_ROBOT=$STEP_ROBOT
    unset STEP_E2E_BATTERY_LOCK
else
    # --down without a step-robot that has project-lock: the same claim, with flock(1).
    echo "No step-robot with project-lock here: claiming $STEP_E2E_PROJECT with flock(1)" >&2
    . "$ROOT/scripts/e2e/flock-claim.sh"
    flock_claim "$STEP_E2E_PROJECT" || exit 1
    export STEP_E2E_BATTERY_LOCK=flock
    unset STEP_E2E_BATTERY_STEP_ROBOT
fi
PROJECT=$STEP_E2E_PROJECT
# The base Compose file reads .devcontainer/.env; never replace a developer's own.
[[ -f .devcontainer/.env ]] || cp .devcontainer/.env.development .devcontainer/.env
OUTPUT=${STEP_E2E_OUTPUT_DIR:-$ROOT/.cache/backend-e2e/$PROJECT}
mkdir -p "$OUTPUT"
OUTPUT=$(cd -- "$OUTPUT" && pwd)
export STEP_E2E_OUTPUT_DIR=$OUTPUT
# A kept run records its project and ownership token here for --down, and its step-robot beside.
retained="$OUTPUT/.battery-run"
retained_step_robot="$OUTPUT/.battery-step-robot"

if $down; then
    [[ -f $retained ]] || { echo "No retained battery run for $PROJECT in $OUTPUT" >&2; exit 1; }
    read -r owner token kept_overlays < "$retained" || true
    [[ ${owner:-} == "$PROJECT" && ${token:-} =~ ^[a-zA-Z0-9_-]+$ ]] ||
        { echo "No retained battery run for $PROJECT in $OUTPUT" >&2; exit 1; }
    if [[ -n ${kept_overlays:-} ]]; then
        export STEP_E2E_COMPOSE_OVERLAY=$kept_overlays
    else
        unset STEP_E2E_COMPOSE_OVERLAY
    fi
    STEP_E2E_RUN_TOKEN=$token DOCKER=$DOCKER scripts/e2e/run.sh --down
    rm -f -- "$retained" "$retained_step_robot"
    exit 0
fi
if [[ -f $retained ]]; then
    echo "A retained battery run owns $OUTPUT; remove it with --down first" >&2
    exit 1
fi
# Compose overlays, in order: the portals' (browser lane) or the operator's, the issuer's,
# then the benchmark's (plurality lane).
overlays=()
if selected browser; then
    if [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
        echo 'The browser lane brings its own portal overlay; unset STEP_E2E_COMPOSE_OVERLAY' >&2
        exit 2
    fi
    overlays+=("$ROOT/.devcontainer/docker-compose-robot-portal.yml")
elif [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
    IFS=: read -r -a named <<< "$STEP_E2E_COMPOSE_OVERLAY"
    for overlay in "${named[@]}"; do
        [[ -f $overlay && -r $overlay ]] ||
            { echo 'STEP_E2E_COMPOSE_OVERLAY must name existing readable files, separated by ":"' >&2; exit 2; }
        overlays+=("$(cd -- "$(dirname -- "$overlay")" && pwd)/$(basename -- "$overlay")")
    done
fi
if $stack_lanes && [[ $credential_issuer == test ]]; then
    overlays+=("$ROOT/.devcontainer/docker-compose-robot-credential-issuer.yml")
fi
# The plurality lane's benchmarks: fixed limits on the tally's services.
if selected plurality; then
    overlays+=("$ROOT/.devcontainer/docker-compose-robot-benchmark.yml")
fi
if ((${#overlays[@]})); then
    STEP_E2E_COMPOSE_OVERLAY=$(IFS=:; echo "${overlays[*]}")
    export STEP_E2E_COMPOSE_OVERLAY
else
    unset STEP_E2E_COMPOSE_OVERLAY
fi
echo "Voter credential issuer: $credential_issuer"

# The portal images' tag: local (default, as CI and the backend E2E images), any other
# name, or tree for a digest of HEAD and the uncommitted changes, so a run on a shared
# Docker host never replaces another checkout's portal images.
tree_tag() { "$STEP_ROBOT" tree-tag; }
STEP_E2E_IMAGE_TAG=${STEP_E2E_IMAGE_TAG:-local}
if [[ $STEP_E2E_IMAGE_TAG == tree ]]; then STEP_E2E_IMAGE_TAG=$(tree_tag); fi
[[ $STEP_E2E_IMAGE_TAG =~ ^[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}$ ]] ||
    { echo "Invalid STEP_E2E_IMAGE_TAG: $STEP_E2E_IMAGE_TAG" >&2; exit 2; }
export STEP_E2E_IMAGE_TAG
echo "Portal images tagged $STEP_E2E_IMAGE_TAG"
export STEP_E2E_RUNTIME_IMAGE=${STEP_E2E_RUNTIME_IMAGE:-step-backend-e2e-cargo-packages:local}
export STEP_E2E_BIN_DIR=${STEP_E2E_BIN_DIR:-$ROOT/.cache/backend-e2e/bin}
mkdir -p "$STEP_E2E_BIN_DIR"
STEP_E2E_BIN_DIR=$(cd -- "$STEP_E2E_BIN_DIR" && pwd)
export STEP_E2E_UID STEP_E2E_GID
STEP_E2E_UID=$(id -u) STEP_E2E_GID=$(id -g)
RUN_TOKEN=$$-$RANDOM-$RANDOM
OWNERSHIP_FILE=$OUTPUT/.owned-$RUN_TOKEN

# The Explorer's run metadata: with the lane, paths and seed, a test's replay command; with the
# commit and the Actions run, its history (packages/step-robot/src/explorer.rs).
commit=${STEP_E2E_COMMIT:-$(git rev-parse HEAD 2> /dev/null || true)}
# The seeded background suites read BACKGROUND_SEED; the seed and its replay commands are recorded.
seed_line=$("$STEP_ROBOT" background-seed ${seed:+--seed "$seed"} \
    --record "$OUTPUT/background-seed.json") || exit 2
read -r background_seed seed_source <<< "$seed_line"
[[ -n ${background_seed:-} ]] || exit 2
echo "Background seed $background_seed ($seed_source); replay commands in $OUTPUT/background-seed.json"

files=(-f .devcontainer/docker-compose.yml -f .devcontainer/docker-compose-ci.yml)
for overlay in ${overlays[@]+"${overlays[@]}"}; do files+=(-f "$overlay"); done
compose() {
    $DOCKER compose --project-name "$PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" "$@"
}
# Only registry fetches are retried, and only after a transient network error.
pulling() {
    "$STEP_ROBOT" retry \
        --attempts "${STEP_E2E_PULL_ATTEMPTS:-${STEP_E2E_FETCH_ATTEMPTS:-3}}" \
        --delays "${STEP_E2E_PULL_DELAYS:-${STEP_E2E_FETCH_DELAYS:-30,90}}" \
        --jitter "${STEP_E2E_PULL_JITTER:-0}" --jitter-seed "${STEP_E2E_PULL_JITTER_SEED:-$PROJECT}" -- \
        $DOCKER compose --project-name "$PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" pull "$@"
}
image_plan() { compose config --format json | "$STEP_ROBOT" image-plan "$@"; }
# MinIO refuses writes on a nearly full filesystem and Robot needs space for its output.
free_space() {
    scripts/e2e/free_space.sh "$1" "$OUTPUT" "$($DOCKER info --format '{{.DockerRootDir}}' 2> /dev/null || true)"
}
# What run.sh starts, read from run.sh itself so the two never disagree.
listed=$(sed -n '/^SERVICES=(/,/^)/p' scripts/e2e/run.sh | sed '1d;$d' | tr -s ' ' '\n' | sed '/^$/d')
services=()
for service in $listed; do services+=("$service"); done
((${#services[@]})) || { echo 'No SERVICES list in scripts/e2e/run.sh' >&2; exit 1; }
portals=(voting-portal admin-portal portal-browser)
started=(${services[@]+"${services[@]}"} driver)
if selected browser; then started+=("${portals[@]}"); fi
# Every line of a command's output, or the run stops with the command's own error. The
# command runs in a command substitution, so its status is checked (Bash 3.2 has no
# mapfile); the lines land in $lines, one word per line.
lines=()
lines_of() {
    local output line
    output=$("$@") || { echo "Failed: $*" >&2; exit 1; }
    lines=()
    while IFS= read -r line; do [[ -n $line ]] && lines+=("$line"); done <<< "$output"
    return 0
}
battery_tools() {
    awk '!/^#/ && NF >= 3 { n = split($3, names, ","); for (i = 1; i <= n; i++) { name = names[i]; sub(/^bin:/, "", name); print name } }' \
        "$battery/common/core-tools.txt"
}

dry_lanes
if $build_only; then
    STEP_E2E_MIN_FREE_GB=${STEP_E2E_MIN_FREE_GB:-0} STEP_E2E_WARN_FREE_GB=${STEP_E2E_WARN_FREE_GB:-10} \
        free_space build || exit 1
else
    free_space "battery run" || exit 1
fi

if [[ -n $load_images ]]; then
    for archive in "$load_images"/*.tar.zst; do
        [[ -f $archive ]] || { echo "No image archive in $load_images" >&2; exit 1; }
        echo "Loading $archive"
        zstd -dc -- "$archive" | $DOCKER load
    done
fi
backend_flags=()
$images || backend_flags+=(--skip-images)
$build || backend_flags+=(--skip-build)
# Images: run.sh builds the stack's; the browser lane's portals build here.
if $images && selected browser; then compose build voting-portal admin-portal; fi
if $images && ! $stack_lanes; then
    # The core lane needs only the runtime image the binaries build in.
    STEP_E2E_IMAGES=harvest DOCKER=$DOCKER scripts/e2e/run.sh --build-only --skip-build
fi
# The stack's images and service binaries: run.sh builds them, before it is asked to start.
if $stack_lanes && { $images || $build; }; then
    DOCKER=$DOCKER scripts/e2e/run.sh --build-only ${backend_flags[@]+"${backend_flags[@]}"}
fi
# build.sh runs inside the runtime image that run.sh builds above. A clean
# runner has no local image until that build finishes, even on the stack lane.
if $build; then STEP_E2E_BINARIES=battery DOCKER=$DOCKER scripts/e2e/build.sh; fi
if [[ -n $save_images ]]; then
    stack_images=() extra_images=()
    if $stack_lanes; then
        lines_of image_plan saved "${services[@]}" driver
        stack_images=(${lines[@]+"${lines[@]}"})
    else
        stack_images=("$STEP_E2E_RUNTIME_IMAGE")
    fi
    if selected browser; then
        lines_of image_plan saved "${started[@]}"
        for image in ${lines[@]+"${lines[@]}"}; do
            [[ " ${stack_images[*]} " == *" $image "* ]] || extra_images+=("$image")
        done
    fi
    mkdir -p "$save_images"
    $DOCKER save "${stack_images[@]}" | zstd -T0 -3 -q -o "$save_images/stack-images.tar.zst"
    if ((${#extra_images[@]})); then
        $DOCKER save "${extra_images[@]}" | zstd -T0 -3 -q -o "$save_images/overlay-images.tar.zst"
    fi
fi
missing=()
if selected core; then
    lines_of battery_tools
    ((${#lines[@]})) || { echo "No tools in $battery/common/core-tools.txt" >&2; exit 1; }
    for tool in "${lines[@]}"; do
        [[ -x $STEP_E2E_BIN_DIR/$tool ]] || missing+=("$STEP_E2E_BIN_DIR/$tool")
    done
fi
# step-robot runs every lane (and is built with the core tools), and serves the test voter
# credential issuer of any stack.
if selected plurality || selected stack || selected browser || { $stack_lanes && [[ $credential_issuer == test ]]; }; then
    [[ -x $STEP_E2E_BIN_DIR/step-robot ]] || missing+=("$STEP_E2E_BIN_DIR/step-robot")
fi
if ((${#missing[@]})); then
    echo "Missing battery tool(s): ${missing[*]}. Build them (without --skip-build)." >&2
    exit 1
fi
$build_only && exit 0
if ! $images; then
    needed=("$STEP_E2E_RUNTIME_IMAGE")
    if $stack_lanes; then
        lines_of image_plan saved "${started[@]}"
        needed+=(${lines[@]+"${lines[@]}"})
    fi
    for image in "${needed[@]}"; do
        $DOCKER image inspect "$image" > /dev/null 2>&1 || missing+=("$image")
    done
    if ((${#missing[@]})); then
        echo "Missing image(s): ${missing[*]}. Build them (without --skip-images) or load the" \
            "build job's archives with --load-images." >&2
        exit 1
    fi
fi

results="$OUTPUT/robot"
failed=()
# The project is claimed (and released) by run.sh, or here when no stack starts.
assert_unused_project() {
    local resources kind
    resources=$($DOCKER ps --all --quiet --filter "label=com.docker.compose.project=$PROJECT") || return
    [[ -z $resources ]] || { echo "Project $PROJECT already has containers" >&2; return 1; }
    for kind in network volume; do
        resources=$($DOCKER "$kind" ls --quiet --filter "label=com.docker.compose.project=$PROJECT") || return
        [[ -z $resources ]] || { echo "Project $PROJECT already has ${kind}s" >&2; return 1; }
    done
}
owned() { [[ -f $OWNERSHIP_FILE && $(< "$OWNERSHIP_FILE") == "$PROJECT" ]]; }
teardown() {
    owned || return 0
    STEP_E2E_RUN_TOKEN=$RUN_TOKEN DOCKER=$DOCKER scripts/e2e/run.sh --down > "$OUTPUT/battery-down.log" 2>&1
}
# Before a stack lane: enough space, and no service unhealthy, restarting or exited with an error.
stack_ready() {
    local failing
    free_space "$1 lane" || return 1
    failing=$(compose ps --all --format '{{.Service}} {{.State}} {{.Health}} {{.ExitCode}}' | awk '
        $3 == "unhealthy" || $2 == "restarting" || $2 == "dead" || ($2 == "exited" && $NF != 0) {
            print $1
        }' | sort -u | tr '\n' ' ')
    if [[ -n $failing ]]; then
        echo "Not starting the $1 lane: services not healthy: $failing" >&2
        return 1
    fi
}
# The running lane's watchdog (its budget, STEP_E2E_LANE_MINUTES): stopped after the lane, and
# by finish when the run is interrupted mid-lane, so it never outlives the run.
watchdog=''
stop_watchdog() {
    # It finishes an interrupt it started (and leaves its mark) before it stops.
    if [[ -n $watchdog ]]; then
        kill "$watchdog" 2> /dev/null || true
        wait "$watchdog" 2> /dev/null || true
    fi
    watchdog=''
}
robot_in() {
    local lane=$1
    shift
    mkdir -p "$results/$lane"
    echo "Lane $lane: background seed $background_seed"
    local container="$PROJECT-robot-$lane"
    # Past the lane budget step-robot gets SIGINT
    # inside its container (tini passes it on): it stops, fails the cases left and writes its
    # output. 15 minutes later the container is killed. A lane that ran past its budget fails,
    # even when the cases it ran passed: the watchdog leaves a mark the lane's end reads.
    local budget=${STEP_E2E_LANE_SECONDS:-}
    if [[ -z $budget && -n ${STEP_E2E_LANE_MINUTES:-} ]]; then budget=$((STEP_E2E_LANE_MINUTES * 60)); fi
    local overran="$OUTPUT/.lane-overran-$lane"
    rm -f -- "$overran"
    if [[ -n $budget ]]; then
        (
            # Stopped while it sleeps, it ends at once; stopped while it interrupts the lane, it
            # finishes the interrupt and its mark first (stop_watchdog waits for it), so a lane the
            # interrupt ended still fails.
            stopping='' sleeper=''
            trap 'stopping=1; [[ -z $sleeper ]] || kill "$sleeper" 2> /dev/null' TERM
            sleep "$budget" & sleeper=$!
            wait "$sleeper"
            sleeper=''
            [[ -z $stopping ]] || exit 0
            echo "Lane $lane used its budget of $budget seconds; stopping after the running case" >&2
            # The mark only once the interrupt landed: a lane that ended meanwhile did not overrun.
            # An interrupt that failed while the container still runs (or while Docker cannot say)
            # is retried, three attempts in all; when every attempt fails the container is killed
            # outright, and the lane fails.
            interrupted=''
            for attempt in 1 2 3; do
                if $DOCKER kill --signal INT "$container" > /dev/null 2>&1; then
                    interrupted=1
                    break
                fi
                # Only a container Docker says is gone (stopped, or removed with the lane) ends the
                # watchdog quietly; an inspect that failed otherwise leaves it unknown, retried.
                if running=$($DOCKER inspect --format '{{.State.Running}}' "$container" 2>&1); then
                    [[ $running == true ]] || exit 0
                elif [[ $running == *'No such'* ]]; then
                    exit 0
                fi
                echo "Lane $lane: interrupting its container failed (attempt $attempt)" >&2
                sleep 2
            done
            : > "$overran"
            if [[ -z $interrupted ]]; then
                echo "Lane $lane: its container could not be interrupted; killing it" >&2
                $DOCKER kill "$container" > /dev/null 2>&1 || true
                exit 0
            fi
            [[ -z $stopping ]] || exit 0
            sleep 900 & sleeper=$!
            wait "$sleeper"
            [[ -z $stopping ]] || exit 0
            $DOCKER kill "$container" > /dev/null 2>&1 || true
        ) &
        watchdog=$!
    fi
    # Every temporary file of the lane lives under one root inside the driver; the lane guard stops
    # the lane when free space falls under the suite minimum and removes the root at the end.
    local scratch_root="/tmp/step-e2e-$lane"
    # Every lane, the browser lane included, runs on step-robot; its browser keywords speak to
    # the Playwright server at PORTAL_BROWSER_WS_ENDPOINT.
    local runner=(--entrypoint /opt/step-e2e/bin/step-robot driver --explorer "/out/robot/$lane/explorer")
    compose run --rm --no-deps --name "$container" \
        --env "TMPDIR=$scratch_root" --env "STEP_E2E_TMP_ROOT=$scratch_root" \
        --env "STEP_E2E_SUITE_MIN_FREE_MB=${STEP_E2E_SUITE_MIN_FREE_MB:-1024}" \
        --env "STEP_E2E_TMP_REPORT=${STEP_E2E_TMP_REPORT:-}" \
        --env "STEP_E2E_CREDENTIAL_ISSUER=$credential_issuer" --env "STEP_E2E_PRODUCT=$product" \
        --env "STEP_E2E_EVIDENCE_DIR=${STEP_E2E_EVIDENCE-/out/robot/$lane/evidence}" \
        --env "STEP_E2E_LANE=$lane" --env "STEP_E2E_PATHS=$paths" --env "STEP_E2E_SCOPE=${STEP_E2E_SCOPE:-}" \
        --env "STEP_E2E_SHARD=${STEP_E2E_SHARD:-}" --env "STEP_E2E_PLAN=${STEP_E2E_PLAN:-}" \
        --env "STEP_E2E_COMMIT=$commit" \
        --env "STEP_E2E_RUN_ID=${GITHUB_RUN_ID:-}" \
        --env "STEP_E2E_REQUIRE_TOOLS=${STEP_E2E_REQUIRE_TOOLS:-}" \
        "${runner[@]}" \
        --listener LaneGuard \
        --variable "BACKGROUND_SEED:$background_seed" --metadata "Background seed:$background_seed" \
        --variable "RANDOM_SEED:$background_seed" \
        --variable "RANDOM_EXTRA_SEEDS:${STEP_ROBOT_RANDOM_EXTRA_SEEDS:-0}" \
        --variable "RANDOM_STACK_SEEDS:${STEP_ROBOT_RANDOM_STACK_SEEDS:-1}" \
        --outputdir "/out/robot/$lane" --runemptysuite "$@" || failed+=("$lane")
    stop_watchdog
    if [[ -f $overran ]]; then
        rm -f -- "$overran"
        echo "Lane $lane ran past its budget: it fails" >&2
        if [[ " ${failed[*]-} " != *" $lane "* ]]; then failed+=("$lane"); fi
    fi
    # A lane that wrote no output ran nothing anyone can read: it fails.
    if [[ ! -f $results/$lane/output.xml && " ${failed[*]-} " != *" $lane "* ]]; then failed+=("$lane"); fi
}
# The plurality lane's benchmarks judge each service's peak memory: the host samples the
# services' cgroups into the lane's results, where the driver reads its cases' windows
# (scripts/e2e/sample-memory.sh). A required service with no running container is passed
# without one, so the sampler names it and the benchmark cases fail; every other running
# container of the stack is sampled for its CPU, since the cases calibrate the runner only
# once the whole stack is idle.
memory_services=(windmill trustee1 trustee2 harvest postgres postgres-b4v6 keycloak)
memory_sampler=''
start_memory_sampler() {
    local service id pairs=() others=()
    for service in "${memory_services[@]}"; do
        id=$(compose ps --quiet "$service" 2> /dev/null | head -n 1)
        pairs+=("$service=$id")
    done
    while read -r service id; do
        [[ -n $service && -n ${id:-} ]] || continue
        [[ " ${memory_services[*]} " == *" $service "* ]] && continue
        others+=("$service=$id")
    done < <(compose ps --format '{{.Service}} {{.ID}}' 2> /dev/null)
    DOCKER=$DOCKER scripts/e2e/sample-memory.sh "$OUTPUT/benchmarks/memory.tsv" \
        "${STEP_E2E_MEMORY_SAMPLE_SECONDS:-1}" "${pairs[@]}" -- ${others[@]+"${others[@]}"} &
    memory_sampler=$!
}
stop_memory_sampler() {
    if [[ -n $memory_sampler ]]; then
        kill "$memory_sampler" 2> /dev/null || true
        wait "$memory_sampler" 2> /dev/null || true
        memory_sampler=''
    fi
}
# Any OOM kill the sampler counted fails the run, wherever it fell: the benchmark cases answer
# for those from the lane's start to their last calibration, this for those after the last case
# (and, since a container's count starts with the container, for any during the stack's start).
memory_oom_kills() {
    local samples="$OUTPUT/benchmarks/memory.tsv" killed
    [[ -f $samples ]] || return 0
    killed=$(awk -F '\t' '$1 !~ /^#/ && NF >= 5 && $3 != "cpu" && $5 + 0 > 0 { print $2 }' "$samples" | sort -u)
    [[ -z $killed ]] && return 0
    echo "The kernel killed processes of these services for lack of memory since their containers started: ${killed//$'\n'/ }" >&2
    return 1
}
report() {
    local outputs=() lane mode=--report-only ran=() set=pr
    for lane in core plurality stack browser; do
        [[ -f "$results/$lane/output.xml" ]] && outputs+=("$results/$lane/output.xml")
    done
    [[ $coverage_mode == strict ]] && mode=--strict
    $nightly && set=all
    for lane in core stack browser; do selected "$lane" && ran+=("$lane"); done
    "$STEP_ROBOT" coverage "$mode" \
        --require-lanes "$(IFS=,; echo "${ran[*]-}")" --browser-set "$set" \
        --report-dir "$OUTPUT/coverage" ${outputs[@]+"${outputs[@]/#/--robot-output=}"} \
        || failed+=(coverage)
    "$STEP_ROBOT" scan-artifacts "$OUTPUT" || failed+=(secret-scan)
    # Lanes that ran must have selected at least one case between them.
    if ((${#outputs[@]})); then
        check_selection "${outputs[@]}" || failed+=(empty-selection)
    fi
}
finish() {
    local status=$?
    trap - EXIT
    stop_watchdog
    stop_memory_sampler
    if owned; then
        compose ps --all --format '{{.Service}} {{.State}} {{.Health}} {{.ExitCode}}' \
            > "$OUTPUT/services.txt" 2> /dev/null || true
    fi
    report
    if ((${#failed[@]})); then
        echo "Failed: ${failed[*]}" >&2
        ((status)) || status=1
    fi
    if $keep && owned; then
        printf '%s %s %s\n' "$PROJECT" "$RUN_TOKEN" "${STEP_E2E_COMPOSE_OVERLAY:-}" > "$retained"
        printf '%s\n' "$STEP_ROBOT" > "$retained_step_robot"
        printf 'Retained %s. Remove it with: STEP_E2E_PROJECT=%s STEP_E2E_OUTPUT_DIR=%q STEP_E2E_STEP_ROBOT=%q %s --down\n' \
            "$PROJECT" "$PROJECT" "$OUTPUT" "$STEP_ROBOT" scripts/e2e/run-battery.sh
    else
        teardown || status=1
    fi
    exit "$status"
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

echo "Starting $PROJECT. Results: $OUTPUT"
if $stack_lanes; then
    lines_of image_plan pulled "${started[@]}"
    pulled=(${lines[@]+"${lines[@]}"})
    if ((${#pulled[@]})); then pulling --quiet "${pulled[@]}"; fi
    # Services, native trustees and B4, bootstrapped by the driver's step-robot; run.sh claims
    # the project with this token.
    # Raw startup logs can contain service credentials. finish records only the service
    # name, state, health and exit code and scans the complete results directory.
    STEP_E2E_RUN_TOKEN=$RUN_TOKEN DOCKER=$DOCKER scripts/e2e/run.sh \
        --keep --bootstrap-only --no-service-logs --skip-images --skip-build
    if selected browser; then
        compose up --detach --wait --wait-timeout 600 --no-build "${portals[@]}"
    fi
else
    assert_unused_project
    printf '%s\n' "$PROJECT" > "$OWNERSHIP_FILE"
fi

for lane in core plurality stack browser; do
    selected "$lane" || continue
    if [[ $lane != core ]]; then stack_ready "$lane" || exit 1; fi
    args=()
    while IFS= read -r arg; do args+=("$arg"); done <<< "$(lane_args "$lane")"
    if [[ $lane == plurality ]]; then start_memory_sampler; fi
    robot_in "$lane" "${args[@]}"
    if [[ $lane == plurality ]]; then
        stop_memory_sampler
        memory_oom_kills || failed+=(plurality-oom)
    fi
done
