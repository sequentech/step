#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Run the five-ballot election and the configuration battery on one isolated 10.1 stack.
# step-robot (packages/step-robot) runs every lane, the browser lane included, and the harness
# tools (selection, dry runs, checks, image plans, reports).
#
# Environment, besides scripts/e2e/build.sh's:
#   STEP_E2E_PRODUCT        ovcs or release-10.1 (default: scripts/e2e/product); every lane
#                           excludes the cases tagged product:<the other product>
#   STEP_E2E_STEP_ROBOT     the host's step-robot, which runs the harness tools and holds the
#                           project lock; it must have project-lock. Default: for --down, the
#                           one the kept run recorded, if it is the user's own and in this
#                           checkout's bin or cargo target directory; with --skip-build or
#                           --down, STEP_E2E_BIN_DIR/step-robot if it runs on this host and
#                           has project-lock; else this checkout's, built with cargo. --down
#                           builds nothing: with none of them it claims the project with
#                           flock(1) instead (scripts/e2e/flock-claim.sh) and removes the
#                           stack all the same, or, without flock(1), says how to remove it
#                           by hand
#   STEP_ROBOT_RANDOM_EXTRA_SEEDS  random elections the core lane adds, derived from the
#                           seed (default 0)
#   STEP_ROBOT_RANDOM_STACK_SEEDS  random elections the stack case runs, the seed's first
#                           (default 1)
#   STEP_E2E_COMPOSE_OVERLAY  a Compose overlay added to the stack. The browser lane needs the
#                           portals: when it is selected and this is unset, the portal overlay
#                           (.devcontainer/docker-compose-robot-portal.yml) is used
#   STEP_E2E_COMMIT         the commit the Explorer records (default: git rev-parse HEAD; CI
#                           names a pull request's head, not its merge commit)
#   STEP_E2E_SCOPE          full when the run is one shard of a full CI run
#   STEP_E2E_SHARD, STEP_E2E_PLAN  the CI shard this run is, and a full run's plan
#                           (shard=lanes ...): the Explorer's diff reads a lane as whole only
#                           when a report holds every shard the plan gave it
#   STEP_E2E_LANE_MINUTES   per-lane budget; past it the lane's runner is interrupted and the
#                           lane fails (STEP_E2E_LANE_SECONDS, in seconds, takes precedence: the
#                           script's tests use it)
#   STEP_E2E_MEMORY_SAMPLE_SECONDS  how often the plurality lane samples the services' memory
#                           (default 1; scripts/e2e/sample-memory.sh)
#   STEP_E2E_REQUIRE_TOOLS  1 (as CI sets): a benchmark case without CPU samples to say whether
#                           the stack was idle fails instead of calibrating anyway
#
# Every selected lane runs: none is skipped. A run whose lanes select no case fails, filtered
# or not (step-robot select --require), in the dry run as after the lanes.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
original=("$@")
keep=false down=false images=true build=true dry_only=false nightly=false build_only=false
save_images='' load_images=''
lanes=core,plurality,stack,browser
each_lane=()
filters=() includes=() paths='' seed='' chosen=()
usage='run.sh [--suite robot] [--lanes core,plurality,stack,browser] [--paths DIR|SUITE.robot,...]
       [--include TAG] [--exclude TAG] [--test NAME] [--seed N] [--nightly] [--keep] [--skip-images]
       [--skip-build] [--build-only] [--save-images DIR] [--load-images DIR] [--dry-run-only] | --down'
while (($#)); do
    case "$1" in
        --suite)
            case "${2:-}" in
                robot) ;;
                *) echo 'Use --suite robot' >&2; exit 2 ;;
            esac
            shift ;;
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
        --save-images) save_images=${2:?--save-images needs a directory}; shift ;;
        --load-images) load_images=${2:?--load-images needs a directory}; images=false; shift ;;
        --skip-build) build=false ;;
        --help|-h) echo "$usage"; exit 0 ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done
selected() { [[ ",$lanes," == *",$1,"* ]]; }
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
battery=scripts/e2e/robot/battery
# --down removes the project it is named, and nothing runs before that name is checked: not
# even the step-robot the kept run recorded.
if $down && [[ -z ${STEP_E2E_PROJECT:-} ]]; then
    echo '--down requires an explicit STEP_E2E_PROJECT' >&2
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
# lies in the run's output directory, which the driver container mounts read-write, so the path
# it names is run only when the record and that file are the user's own and not links, and the
# file lies in one of this checkout's step-robot directories: STEP_E2E_BIN_DIR, an image tag's
# bin directory or the cargo target's debug directory.
recorded_step_robot() {
    local record=$1 path directory output allowed target=${CARGO_TARGET_DIR:-rust-local-target}
    [[ -f $record ]] || return 0
    [[ $target == /* ]] || target=$root/packages/$target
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
    for allowed in "${STEP_E2E_BIN_DIR:-}" "$root/.cache/robot-election/bin/$(basename -- "$directory")" "$target/debug" "$root/packages/target/debug"; do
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
# the one in STEP_E2E_BIN_DIR (or the image tag's binaries, the local tag's for --down); else this
# checkout's, built here with cargo. Each must run here and have project-lock. --down builds
# nothing: with none of them it leaves STEP_ROBOT empty when flock(1) is at hand, to claim the
# project with flock(1) instead, as removing the stack needs only Docker, and otherwise says what
# is missing and how to remove the stack by hand.
step_robot_tools() {
    local bin_dir=${STEP_E2E_BIN_DIR:-} reused='' recorded='' candidate target tag=${STEP_E2E_IMAGE_TAG:-}
    STEP_ROBOT=''
    if $down; then tag=${tag:-local}; fi
    if [[ -z $bin_dir && -n $tag ]]; then
        bin_dir=$root/.cache/robot-election/bin/$tag
    fi
    [[ -n $bin_dir ]] && reused=$bin_dir/step-robot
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
            "${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/$STEP_E2E_PROJECT}/.robot-step-robot")
    fi
    if [[ -z $STEP_ROBOT ]] && { ! $build || $down; }; then
        for candidate in "$recorded" "$reused"; do
            if has_project_lock "$candidate"; then STEP_ROBOT=$candidate; break; fi
        done
    fi
    if [[ -z $STEP_ROBOT ]] && $down; then
        command -v flock > /dev/null 2>&1 && return 0
        printf '%s\n' "--down builds nothing, and found no step-robot with project-lock (STEP_E2E_STEP_ROBOT, the kept run's record, ${reused:-the image tag step-robot}) and no flock(1) to claim $STEP_E2E_PROJECT with." \
            'Set STEP_E2E_STEP_ROBOT to a built step-robot or install flock(1) (util-linux), or, once no run uses the project, remove its stack by hand:' \
            "  docker compose --project-name $STEP_E2E_PROJECT down --volumes --remove-orphans" \
            "  rm -f ${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/$STEP_E2E_PROJECT}/.robot-project" >&2
        exit 2
    fi
    if [[ -z $STEP_ROBOT ]]; then
        echo 'Building step-robot for the harness tools (STEP_E2E_STEP_ROBOT names a built one)' >&2
        target=${CARGO_TARGET_DIR:-rust-local-target}
        [[ $target == /* ]] || target=$root/packages/$target
        CARGO_TARGET_DIR="$target" CARGO_NET_GIT_FETCH_WITH_CLI=true \
            cargo build --locked --quiet --manifest-path packages/step-robot/Cargo.toml ||
            { echo 'Could not build step-robot; check Git access to robot-rust or set STEP_E2E_STEP_ROBOT to a built one' >&2; exit 2; }
        STEP_ROBOT=$target/debug/step-robot
        has_project_lock "$STEP_ROBOT" || { echo "No step-robot with project-lock at $STEP_ROBOT" >&2; exit 2; }
    fi
    # Absolute, for the kept run's record.
    STEP_ROBOT=$(cd -- "$(dirname -- "$STEP_ROBOT")" && pwd)/$(basename -- "$STEP_ROBOT")
}
# --down needs it too: it holds the project lock.
step_robot_tools
# The product line this branch tests: scripts/e2e/product (release-10.1), unless STEP_E2E_PRODUCT
# names another. The battery's stories are shared with the OVCS branch: every lane (dry runs
# included) leaves out the cases only the other product supports (tag product:<other>), and the
# driver's libraries read the product from STEP_E2E_PRODUCT.
if ! $down; then
    product=$("$STEP_ROBOT" product) && exclusion=$("$STEP_ROBOT" product --exclude) &&
        [[ -n $product && -n $exclusion ]] ||
        { echo 'STEP_E2E_PRODUCT or scripts/e2e/product must name ovcs or release-10.1' >&2; exit 2; }
    export STEP_E2E_PRODUCT=$product
    filters+=(--exclude "$exclusion")
fi
# The battery directories or suite files the core, stack and browser lanes run, for sharded CI jobs.
targets=("$battery")
if [[ -n $paths ]]; then
    targets=()
    for path in ${paths//,/ }; do
        [[ -d $battery/$path || ( -f $battery/$path && $path == *.robot ) ]] ||
            { echo "No battery directory or suite $path" >&2; exit 2; }
        targets+=("$battery/$path")
    done
fi

lane_filters() {
    local tag=$1
    if ((${#includes[@]})); then
        for include in ${includes[@]+"${includes[@]}"}; do printf '%s\n' --include "${tag}AND${include}"; done
    else
        printf '%s\n' --include "$tag"
    fi
    for filter in ${filters[@]+"${filters[@]}"}; do printf '%s\n' "$filter"; done
}
# What a lane runs, one argument per line: its name, tag selection, variables and suites.
lane_selection() {
    local scope
    case "$1" in
        core) printf '%s\n' --name 'Core lane'; lane_filters lane-core; printf '%s\n' "${targets[@]}" ;;
        plurality)
            for filter in ${filters[@]+"${filters[@]}"}; do printf '%s\n' "$filter"; done
            for include in ${includes[@]+"${includes[@]}"}; do printf '%s\n' --include "$include"; done
            printf '%s\n' --variable "ELECTORATE:${STEP_ROBOT_ELECTORATE:-5}" scripts/e2e/robot/plurality.robot ;;
        stack) printf '%s\n' --name 'Stack lane'; lane_filters lane-stack; printf '%s\n' "${targets[@]}" ;;
        browser)
            scope='lane-browserANDpr'
            $nightly && scope='lane-browser'
            printf '%s\n' --name 'Browser lane'; lane_filters "$scope"; printf '%s\n' "${targets[@]}" ;;
    esac
}
# step-robot checks every lane: every keyword the lanes reach must be ported to Rust. The
# arguments are the step-robot command, on the host or in the driver. With dry_outputs set,
# each lane writes its dry run's output there, for the selection check.
dry_outputs=''
step_robot_dry_run() {
    local lane args output
    for lane in core plurality stack browser; do
        selected "$lane" || continue
        args=()
        while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection "$lane")
        output=(--output NONE)
        if [[ -n $dry_outputs ]]; then output=(--output "$dry_outputs/$lane.xml" --log NONE --report NONE); fi
        "$@" --dryrun --require-ported --console dotted "${output[@]}" --runemptysuite "${args[@]}" || return 1
    done
}
# A selection that chooses no case in any lane that ran fails the run, filtered or not; with
# --lanes, each lane it names must select a case.
check_selection() {
    "$STEP_ROBOT" select --require ${each_lane[@]+"${each_lane[@]}"} --lanes "$lanes" ${paths:+--paths "$paths"} ${chosen[@]+"${chosen[@]}"} \
        "${targets[@]/#/--target=}" --target=scripts/e2e/robot/plurality.robot "$@"
}

if $dry_only; then
    # The host has no driver: the host's step-robot checks the lanes, the harness and that the
    # lanes select at least one case.
    status=0
    dry_outputs=$(mktemp -d)
    if step_robot_dry_run "$STEP_ROBOT"; then
        check_selection "$dry_outputs"/*.xml || status=1
    else
        status=1
    fi
    rm -rf -- "$dry_outputs"
    dry_outputs=''
    "$STEP_ROBOT" check-harness || status=1
    dry_report="${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/dry-run}/coverage"
    "$STEP_ROBOT" coverage --report-only --report-dir "$dry_report" || status=1
    # Catch report collisions before building or starting any of the stacks.
    "$STEP_ROBOT" scan-artifacts "$dry_report" || status=1
    exit "$status"
fi

export STEP_E2E_PROJECT=${STEP_E2E_PROJECT:-step-robot-10-1-$(id -u)-$$-$RANDOM}
# Hold the claim through the stack start, every lane and the cleanup (step-robot project-lock:
# a private lock file per project, inherited by build.sh and every process the run starts, the
# memory sampler and the lane watchdog included: while one of them outlives a killed run it may
# still act on the project, so the project stays claimed until it ends).
if [[ -n $STEP_ROBOT ]]; then
    if ! "$STEP_ROBOT" project-lock --check "$STEP_E2E_PROJECT"; then
        exec "$STEP_ROBOT" project-lock "$STEP_E2E_PROJECT" -- "$root/scripts/e2e/run.sh" ${original[@]+"${original[@]}"}
    fi
else
    # --down without a step-robot that has project-lock: the same claim, with flock(1).
    echo "No step-robot with project-lock here: claiming $STEP_E2E_PROJECT with flock(1)" >&2
    . "$root/scripts/e2e/flock-claim.sh"
    flock_claim "$STEP_E2E_PROJECT" || exit 1
fi

# Uncommitted changes get their own images: the tag adds a digest of them.
tree_tag() { "$STEP_ROBOT" tree-tag; }
# --down reads no image: any tag resolves the configuration it removes.
if $down; then STEP_E2E_IMAGE_TAG=${STEP_E2E_IMAGE_TAG:-local}; fi
export STEP_E2E_IMAGE_TAG=${STEP_E2E_IMAGE_TAG:-$(tree_tag)}
export STEP_E2E_RUNTIME_IMAGE=${STEP_E2E_RUNTIME_IMAGE:-step-robot-10-1-cargo:$STEP_E2E_IMAGE_TAG}
export STEP_E2E_BIN_DIR=${STEP_E2E_BIN_DIR:-$root/.cache/robot-election/bin/$STEP_E2E_IMAGE_TAG}
export STEP_E2E_OUTPUT_DIR=${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/$STEP_E2E_PROJECT}
mkdir -p "$STEP_E2E_BIN_DIR" "$STEP_E2E_OUTPUT_DIR"
STEP_E2E_BIN_DIR=$(cd -- "$STEP_E2E_BIN_DIR" && pwd)
STEP_E2E_OUTPUT_DIR=$(cd -- "$STEP_E2E_OUTPUT_DIR" && pwd)
export STEP_E2E_UID=$(id -u) STEP_E2E_GID=$(id -g)
# The Explorer's run metadata: with the lane, paths and seed, a test's replay command; with the
# commit and the Actions run, its history (packages/step-robot/src/explorer.rs).
commit=${STEP_E2E_COMMIT:-$(git rev-parse HEAD 2> /dev/null || true)}
# The seeded background suites read BACKGROUND_SEED; the seed and its replay commands are recorded.
if ! $down; then
    read -r background_seed seed_source < <("$STEP_ROBOT" background-seed ${seed:+--seed "$seed"} \
        --record "$STEP_E2E_OUTPUT_DIR/background-seed.json") || exit 2
    [[ -n ${background_seed:-} ]] || exit 2
    echo "Background seed $background_seed ($seed_source); replay commands in $STEP_E2E_OUTPUT_DIR/background-seed.json"
fi
marker="$STEP_E2E_OUTPUT_DIR/.robot-project"
# A kept run records its step-robot beside the marker, for --down.
retained_step_robot="$STEP_E2E_OUTPUT_DIR/.robot-step-robot"
# The browser lane runs against the portals: with no overlay named, it brings the portal
# overlay itself, so a selected browser lane always runs.
if selected browser && [[ -z ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
    export STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-robot-portal.yml
fi
files=(-f .devcontainer/docker-compose.yml -f .devcontainer/docker-compose-robot.yml)
if [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then files+=(-f "$STEP_E2E_COMPOSE_OVERLAY"); fi
# The plurality lane's benchmarks: fixed limits on the tally's services.
if selected plurality; then files+=(-f .devcontainer/docker-compose-robot-benchmark.yml); fi
compose() {
    docker compose -p "$STEP_E2E_PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" "$@"
}
# Image builds and pulls fetch from registries and package mirrors; only they are retried, and
# only after a transient network error (step-robot retry). Pulls may wait longer and spread
# their retries with a jitter chosen by STEP_E2E_PULL_JITTER_SEED.
retrying() {
    "$STEP_ROBOT" retry "$@"
}
fetching() {
    retrying --attempts "${STEP_E2E_FETCH_ATTEMPTS:-3}" --delays "${STEP_E2E_FETCH_DELAYS:-30,90}" -- \
        docker compose -p "$STEP_E2E_PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" "$@"
}
pulling() {
    retrying --attempts "${STEP_E2E_PULL_ATTEMPTS:-${STEP_E2E_FETCH_ATTEMPTS:-3}}" \
        --delays "${STEP_E2E_PULL_DELAYS:-${STEP_E2E_FETCH_DELAYS:-30,90}}" \
        --jitter "${STEP_E2E_PULL_JITTER:-0}" --jitter-seed "${STEP_E2E_PULL_JITTER_SEED:-$STEP_E2E_PROJECT}" -- \
        docker compose -p "$STEP_E2E_PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" pull "$@"
}
# image_plan saved|buildable|pulled|plan SERVICE...: step-robot image-plan over the resolved
# configuration and every service the given ones depend on.
image_plan() { compose config --format json | "$STEP_ROBOT" image-plan "$@"; }
teardown() {
    # A configuration Compose cannot read (an overlay's required variable unset) makes down
    # fall back to the project named in .devcontainer/.env and remove that stack's volumes.
    if ! compose config --quiet > /dev/null; then
        echo "Compose cannot read the configuration of $STEP_E2E_PROJECT; nothing was removed" >&2
        return 1
    fi
    compose down --volumes --remove-orphans --timeout 20 && rm -f -- "$marker" "$retained_step_robot"
}
if $down; then
    [[ -f "$marker" && $(cat "$marker") == "$STEP_E2E_PROJECT" ]] || {
        echo "No retained Robot run for $STEP_E2E_PROJECT in $STEP_E2E_OUTPUT_DIR" >&2; exit 1;
    }
    teardown || exit 1
    exit 0
fi

# An explicit name can already belong to the developer's stack or another run.
label="label=com.docker.compose.project=$STEP_E2E_PROJECT"
if [[ -f "$marker" ]]; then
    echo "A retained Robot run owns $STEP_E2E_OUTPUT_DIR" >&2
    exit 1
fi
for resource in container network volume; do
    list=(docker "$resource" ls -q --filter "$label")
    if [[ $resource == container ]]; then list+=(--all); fi
    found=$("${list[@]}")
    if [[ -n $found ]]; then echo "Compose project $STEP_E2E_PROJECT is in use" >&2; exit 1; fi
done
[[ -f .devcontainer/.env ]] || cp .devcontainer/.env.development .devcontainer/.env
# The harness checks need no stack.
"$STEP_ROBOT" check-harness

# Services an overlay adds start with the stack unless STEP_E2E_EXTRA_SERVICES names them.
if [[ -z ${STEP_E2E_EXTRA_SERVICES+set} && -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
    base=$(docker compose -p "$STEP_E2E_PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e -f .devcontainer/docker-compose.yml \
        -f .devcontainer/docker-compose-robot.yml config --services | sort)
    STEP_E2E_EXTRA_SERVICES=$(comm -13 <(printf '%s\n' "$base") \
        <(compose config --services | sort) | tr '\n' ' ')
fi
read -r -a extra_services <<< "${STEP_E2E_EXTRA_SERVICES:-}"

# MinIO refuses writes (507 XMinioStorageFull) on a nearly full filesystem, and Robot cannot
# finish its output without space, so a stack run checks free space before and between lanes.
# A build only warns by default: cargo reports running out of space itself.
free_space() {
    scripts/e2e/free_space.sh "$1" "$STEP_E2E_OUTPUT_DIR" "$(docker info --format '{{.DockerRootDir}}' 2> /dev/null)"
}
stack_lanes=false
for lane in plurality stack browser; do if selected "$lane"; then stack_lanes=true; fi; done
if $build_only; then
    STEP_E2E_MIN_FREE_GB=${STEP_E2E_MIN_FREE_GB:-0} STEP_E2E_WARN_FREE_GB=${STEP_E2E_WARN_FREE_GB:-10} \
        free_space build || exit 1
elif $stack_lanes; then
    free_space "stack run" || exit 1
fi
services=(devcontainer postgres postgres-keycloak postgres-b3 minio configure-minio
          graphql-engine data-connector-agent keycloak rabbitmq immudb immudb-init
          b3 trustee1 trustee2 harvest windmill beat)
started=("${services[@]}" driver ${extra_services[@]+"${extra_services[@]}"})
stack_images=() all_images=() extra_images=() buildable=()
while IFS= read -r image; do stack_images+=("$image"); done < <(image_plan saved "${services[@]}" driver)
while IFS= read -r image; do all_images+=("$image"); done < <(image_plan saved "${started[@]}")
for image in "${all_images[@]}"; do
    [[ " ${stack_images[*]} " == *" $image "* ]] || extra_images+=("$image")
done
while IFS= read -r service; do buildable+=("$service"); done < <(image_plan buildable "${started[@]}")
image_plan plan "${started[@]}"
if [[ -n $load_images ]]; then
    for archive in "$load_images"/*.tar.zst; do
        [[ -f $archive ]] || { echo "No image archive in $load_images" >&2; exit 1; }
        echo "Loading $archive"
        zstd -dc -- "$archive" | docker load
    done
fi
if $images; then
    fetching build "${buildable[@]}"
else
    missing=()
    for image in "${all_images[@]}"; do
        docker image inspect "$image" > /dev/null 2>&1 || missing+=("$image")
    done
    if ((${#missing[@]})); then
        echo "Missing image(s): ${missing[*]}. Build them (run.sh without --skip-images) or load" \
            "the build job's archives with --load-images; the stack never builds them itself." >&2
        exit 1
    fi
fi
if [[ -n $save_images ]]; then
    mkdir -p "$save_images"
    docker save "${stack_images[@]}" | zstd -T0 -3 -q -o "$save_images/stack-images.tar.zst"
    if ((${#extra_images[@]})); then
        docker save "${extra_images[@]}" | zstd -T0 -3 -q -o "$save_images/overlay-images.tar.zst"
    fi
    ls -l "$save_images"
fi
if $build && $stack_lanes; then scripts/e2e/build.sh; elif $build; then scripts/e2e/build.sh --core-only; fi
if $stack_lanes; then
    for binary in harvest windmill beat step-cli server bb_helper trustee gen_trustee_config; do
        [[ -x "$STEP_E2E_BIN_DIR/$binary" ]] || { echo "Missing $STEP_E2E_BIN_DIR/$binary" >&2; exit 1; }
    done
fi
# step-robot runs every lane; it is built with the battery's tools.
if [[ ! -x "$STEP_E2E_BIN_DIR/step-robot" ]]; then
    echo "Missing $STEP_E2E_BIN_DIR/step-robot, which runs every lane;" \
        "build it (run.sh without --skip-build)." >&2
    exit 1
fi
$build_only && exit 0
results="$STEP_E2E_OUTPUT_DIR/robot"
failed=()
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
    local service=$1 lane=$2 lane_env=()
    shift 2
    # The browser opens the admin portal on the origin its realm client registers for every route
    # (http://localhost:3002/*); real runs refused deep routes on 127.0.0.1:3002. Only this lane's
    # driver gets it: windmill builds event realms from the project's ADMIN_PORTAL_URL.
    if [[ $lane == browser ]]; then
        lane_env=(--env "ADMIN_PORTAL_URL=${STEP_E2E_ADMIN_PORTAL_URL:-http://localhost:3002}")
    fi
    # The plurality lane's eligible voters, which step-robot records as the Electorate run
    # metadata for the Explorer's replay command.
    if [[ $lane == plurality ]]; then
        lane_env=(--env "STEP_ROBOT_ELECTORATE=${STEP_ROBOT_ELECTORATE:-5}")
    fi
    mkdir -p "$results/$lane"
    echo "Lane $lane: background seed $background_seed"
    local container="$STEP_E2E_PROJECT-robot-$lane"
    # Past the lane budget step-robot gets SIGINT
    # inside its container (tini passes it on): it stops, fails the cases left and writes its
    # output. 15 minutes later the container is killed. A lane that ran past its budget fails,
    # even when the cases it ran passed: the watchdog leaves a mark the lane's end reads.
    local budget=${STEP_E2E_LANE_SECONDS:-}
    if [[ -z $budget && -n ${STEP_E2E_LANE_MINUTES:-} ]]; then budget=$((STEP_E2E_LANE_MINUTES * 60)); fi
    local overran="$STEP_E2E_OUTPUT_DIR/.lane-overran-$lane"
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
                if docker kill --signal INT "$container" > /dev/null 2>&1; then
                    interrupted=1
                    break
                fi
                # Only a container Docker says is gone (stopped, or removed with the lane) ends the
                # watchdog quietly; an inspect that failed otherwise leaves it unknown, retried.
                if running=$(docker inspect --format '{{.State.Running}}' "$container" 2>&1); then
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
                docker kill "$container" > /dev/null 2>&1 || true
                exit 0
            fi
            [[ -z $stopping ]] || exit 0
            sleep 900 & sleeper=$!
            wait "$sleeper"
            [[ -z $stopping ]] || exit 0
            docker kill "$container" > /dev/null 2>&1 || true
        ) &
        watchdog=$!
    fi
    # Every temporary file of the lane lives under one root inside the driver; the lane guard stops
    # the lane when free space falls under the suite minimum and removes the root at the end.
    local scratch_root="/tmp/step-e2e-$lane"
    # Every lane, the browser lane included, runs on step-robot; its browser keywords speak to
    # the Playwright server at PORTAL_BROWSER_WS_ENDPOINT.
    local runner=(--entrypoint /opt/step-e2e/bin/step-robot "$service" --explorer "/out/robot/$lane/explorer")
    compose run --rm --no-deps --name "$container" ${lane_env[@]+"${lane_env[@]}"} \
        --env "TMPDIR=$scratch_root" --env "STEP_E2E_TMP_ROOT=$scratch_root" \
        --env "STEP_E2E_SUITE_MIN_FREE_MB=${STEP_E2E_SUITE_MIN_FREE_MB:-1024}" \
        --env "STEP_E2E_TMP_REPORT=${STEP_E2E_TMP_REPORT:-}" \
        --env "STEP_E2E_EVIDENCE_DIR=${STEP_E2E_EVIDENCE-/out/robot/$lane/evidence}" \
        --env "STEP_E2E_LANE=$lane" --env "STEP_E2E_PATHS=$paths" --env "STEP_E2E_SCOPE=${STEP_E2E_SCOPE:-}" \
        --env "STEP_E2E_SHARD=${STEP_E2E_SHARD:-}" --env "STEP_E2E_PLAN=${STEP_E2E_PLAN:-}" \
        --env "STEP_E2E_COMMIT=$commit" \
        --env "STEP_E2E_RUN_ID=${GITHUB_RUN_ID:-}" \
        --env "STEP_E2E_REQUIRE_TOOLS=${STEP_E2E_REQUIRE_TOOLS:-}" \
        --env "STEP_E2E_PRODUCT=$product" "${runner[@]}" \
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
report() {
    local outputs=()
    for lane in core plurality stack browser; do
        [[ -f "$results/$lane/output.xml" ]] && outputs+=("$results/$lane/output.xml")
    done
    local mode=--report-only ran=() set=pr
    [[ ${STEP_E2E_COVERAGE:-report} == strict ]] && mode=--strict
    $nightly && set=all
    for lane in core stack browser; do selected "$lane" && ran+=("$lane"); done
    "$STEP_ROBOT" coverage "$mode" \
        --require-lanes "$(IFS=,; echo "${ran[*]}")" --browser-set "$set" \
        --report-dir "$STEP_E2E_OUTPUT_DIR/coverage" ${outputs[@]+"${outputs[@]/#/--robot-output=}"} \
        || failed+=(coverage)
    "$STEP_ROBOT" scan-artifacts "$STEP_E2E_OUTPUT_DIR" || failed+=(secret-scan)
    # Lanes that ran must have selected at least one case between them, filtered or not.
    if ((${#outputs[@]})); then
        check_selection "${outputs[@]}" || failed+=(empty-selection)
    fi
}
# Only machine state from the disposable project's known services. The health
# probe result codes (including -1 for some Docker probe errors) are enough to
# distinguish a never-ready, restarted, or crashed service without raw logs.
service_health() {
    local service id info
    local pattern='^(created|running|paused|restarting|removing|exited|dead) -?[0-9]+ (true|false) [0-9]+ (starting|healthy|unhealthy|none) [0-9]+( -?[0-9]+){0,5}$'
    printf 'service state exit oom restarts health failures last_probe_exit_codes\n'
    for service in graphql-engine postgres configure-minio windmill b3 postgres-b3 immudb; do
        id=$(compose ps --all --quiet "$service" 2>/dev/null) || id=''
        if [[ $id =~ ^[[:xdigit:]]{12,64}$ ]]; then
            info=$(docker inspect --type container --format \
                '{{.State.Status}} {{.State.ExitCode}} {{.State.OOMKilled}} {{.RestartCount}}{{if .State.Health}} {{.State.Health.Status}} {{.State.Health.FailingStreak}}{{range .State.Health.Log}} {{.ExitCode}}{{end}}{{else}} none 0{{end}}' \
                "$id" 2>/dev/null) || info=''
            if [[ $info =~ $pattern ]]; then
                printf '%s %s\n' "$service" "$info"
                continue
            fi
        fi
        printf '%s unavailable\n' "$service"
    done
}

# Hasura's start, without its raw log: for each of its warning and error lines, and each
# migrations step it reports, only the level, the log type, the kind and the error code and
# message, cut to 160 characters and counted when repeated. A Hasura that restarts before it is
# healthy is otherwise known only by its restart count (service_health).
hasura_startup() {
    local id
    id=$(compose ps --all --quiet graphql-engine 2>/dev/null | head -n 1) || id=''
    [[ $id =~ ^[[:xdigit:]]{12,64}$ ]] || { echo 'hasura-startup unavailable'; return 0; }
    command -v jq > /dev/null || { echo 'hasura-startup unavailable (no jq)'; return 0; }
    docker logs "$id" 2>&1 | jq -Rr '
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

# The plurality lane's benchmarks judge each service's peak memory: the host samples the
# services' cgroups into the lane's results, where the driver reads its cases' windows
# (scripts/e2e/sample-memory.sh). A required service with no running container is passed
# without one, so the sampler names it and the benchmark cases fail; every other running
# container of the stack is sampled for its CPU, since the cases calibrate the runner only
# once the whole stack is idle.
memory_services=(windmill trustee1 trustee2 harvest postgres postgres-b3 immudb keycloak)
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
    scripts/e2e/sample-memory.sh "$STEP_E2E_OUTPUT_DIR/benchmarks/memory.tsv" \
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
    local samples="$STEP_E2E_OUTPUT_DIR/benchmarks/memory.tsv" killed
    [[ -f $samples ]] || return 0
    killed=$(awk -F '\t' '$1 !~ /^#/ && NF >= 5 && $3 != "cpu" && $5 + 0 > 0 { print $2 }' "$samples" | sort -u)
    [[ -z $killed ]] && return 0
    echo "The kernel killed processes of these services for lack of memory since their containers started: ${killed//$'\n'/ }" >&2
    return 1
}

finish() {
    status=$?
    trap - EXIT
    stop_watchdog
    stop_memory_sampler
    if $stack_lanes; then
        compose ps --all --format '{{.Service}} {{.State}} {{.Health}} {{.ExitCode}}' \
            > "$STEP_E2E_OUTPUT_DIR/services.txt" || true
        if (( status != 0 || ${#failed[@]} )); then
            { service_health; hasura_startup; } | tee -a "$STEP_E2E_OUTPUT_DIR/services.txt" || true
        fi
    fi
    report
    if ((${#failed[@]})); then
        echo "Failed: ${failed[*]}" >&2
        ((status)) || status=1
    fi
    if $keep; then
        printf '%s\n' "$STEP_ROBOT" > "$retained_step_robot"
        printf 'Retained %s. To remove: STEP_E2E_OUTPUT_DIR=%q STEP_E2E_PROJECT=%q STEP_E2E_STEP_ROBOT=%q scripts/e2e/run.sh --down\n' \
            "$STEP_E2E_PROJECT" "$STEP_E2E_OUTPUT_DIR" "$STEP_E2E_PROJECT" "$STEP_ROBOT"
    else
        teardown > "$STEP_E2E_OUTPUT_DIR/down.log" 2>&1 || status=1
    fi
    exit "$status"
}
echo "Starting $STEP_E2E_PROJECT ($product, leaving out $exclusion). Results: $STEP_E2E_OUTPUT_DIR"
printf '%s\n' "$STEP_E2E_PROJECT" > "$marker"
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Before any lane: step-robot can run every keyword the selected step-robot lanes reach.
step_robot_dry_run compose run --rm --no-deps -T --env "STEP_E2E_PRODUCT=$product" \
    --entrypoint /opt/step-e2e/bin/step-robot driver ||
    { echo 'step-robot cannot run every keyword of the selected lanes; see above.' >&2; exit 1; }
if selected core; then
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection core)
    robot_in driver core "${args[@]}"
fi
$stack_lanes || exit 0

pulled=()
while IFS= read -r service; do pulled+=("$service"); done < <(image_plan pulled "${started[@]}")
if ((${#pulled[@]})); then pulling --quiet "${pulled[@]}"; fi
# Hasura restarts on its own (restart: always), and a start that kept restarting it while the
# rest of the stack came up healthy made compose give up on it: when it is the only service not
# ready, it is waited for once more, and its start is said, before the run fails.
unready_services() {
    compose ps --all --format '{{.Service}}\t{{.State}}\t{{.Health}}\t{{.ExitCode}}' 2>/dev/null |
        awk -F '\t' '!(($2 == "running" && ($3 == "" || $3 == "healthy")) || ($2 == "exited" && $4 == 0)) { print $1 }'
}
# A failed start keeps compose's own exit status, whether or not Hasura is given a second wait.
stack_status=0
compose up --detach --wait --wait-timeout 900 --no-build --pull never "${services[@]}" \
    ${extra_services[@]+"${extra_services[@]}"} || stack_status=$?
if ((stack_status != 0)); then
    [[ $(unready_services) == graphql-engine ]] || exit "$stack_status"
    echo 'Hasura alone was not ready when the stack started; waiting for it once more.' >&2
    { service_health; hasura_startup; } >&2 || true
    compose up --detach --wait --wait-timeout 300 --no-build --pull never graphql-engine
fi
# The driver's step-robot waits for the super tenant and prepares the administrator and the Braid
# trustees; exit status 3: the tenant's keys are published but Hasura still rejects its tokens.
bootstrap() { compose run --rm --no-deps --entrypoint /opt/step-e2e/bin/step-robot driver bootstrap; }
if bootstrap; then
    :
else
    status=$?
    [[ $status == 3 ]] || exit "$status"
    compose restart graphql-engine
    compose up --detach --wait --wait-timeout 300 graphql-engine
    bootstrap
fi
if selected plurality; then
    stack_ready plurality || exit 1
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection plurality)
    start_memory_sampler
    robot_in driver plurality "${args[@]}"
    stop_memory_sampler
    memory_oom_kills || failed+=(plurality-oom)
fi
if selected stack; then
    stack_ready stack || exit 1
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection stack)
    robot_in driver stack "${args[@]}"
fi
if selected browser; then
    stack_ready browser || exit 1
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection browser)
    robot_in "${STEP_E2E_BROWSER_DRIVER:-driver}" browser "${args[@]}"
fi
