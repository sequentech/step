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
#   --lanes         lanes to run (default all four); core needs only the native tools
#   --paths         battery directories or suite files under scripts/e2e/robot/battery
#   --include, --exclude, --test  Robot filters, applied inside each lane's own tag
#   --seed          seed of the seeded background suites (default STEP_ROBOT_BACKGROUND_SEED, else 1)
#   --nightly       every browser combination, not only those tagged pr
#   --keep          leave the stack running; remove it with STEP_E2E_PROJECT=... --down
#   --skip-images   reuse the service and portal images already built or loaded
#   --skip-build    reuse the binaries and battery tools already in STEP_E2E_BIN_DIR
#   --build-only    build what the selected lanes need, then stop without a stack
#   --save-images   write the stack's (and the portals') images as archives to DIR
#   --load-images   load archives written by --save-images; implies --skip-images
#   --dry-run-only  Robot dry run, harness check and coverage report; no Docker
#
# The stack is OVCS's own: scripts/e2e/run.sh --keep --bootstrap-only starts and
# bootstraps it under this run's project lock and ownership token, and
# scripts/e2e/run.sh --down removes it. The browser lane adds
# .devcontainer/docker-compose-robot-portal.yml.
#
# Signing-key freshness: the published keys' Cache-Control is AWS_S3_JWKS_CACHE_POLICY
# (.devcontainer/.env.development, max-age=1); an operator's exported value wins.
#
# Environment, besides scripts/e2e/run.sh's and scripts/e2e/build.sh's:
#   STEP_E2E_PRODUCT           ovcs or release-10.1 (default: scripts/e2e/product); every lane
#                              excludes the cases tagged product:<the other product>
#   STEP_E2E_STEP_ROBOT        the host's step-robot, which runs the harness tools (selection,
#                              dry runs, checks, image plans, reports). Default: with --skip-build,
#                              STEP_E2E_BIN_DIR/step-robot if it runs on this host; else this
#                              checkout's, built with cargo
#   STEP_E2E_BATTERY_COVERAGE  report (default) or strict
#   STEP_E2E_IMAGE_TAG         tag of the portal images: local (default), a name, or tree
#                              (HEAD plus a digest of uncommitted changes)
#   STEP_E2E_LANE_MINUTES      per-lane budget; past it the lane's runner is interrupted
#   STEP_E2E_MIN_FREE_GB, STEP_E2E_WARN_FREE_GB  free-space gate (scripts/e2e/free_space.sh)
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$ROOT"
DOCKER=${DOCKER:-docker}
original=("$@")
keep=false down=false images=true build=true dry_only=false nightly=false build_only=false
save_images='' load_images=''
lanes=core,plurality,stack,browser
filters=() includes=() chosen=() paths='' seed=''
while (($#)); do
    case "$1" in
        --suite) [[ ${2:-} == battery ]] || { echo 'run-battery.sh runs only --suite battery' >&2; exit 2; }; shift ;;
        --lanes) lanes=${2:?--lanes needs a list}; shift ;;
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
for lane in ${lanes//,/ }; do
    case "$lane" in core|plurality|stack|browser) ;; *) echo "Unknown lane: $lane" >&2; exit 2 ;; esac
done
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
# The host's step-robot runs the harness tools: STEP_E2E_STEP_ROBOT; with --skip-build, the one
# in STEP_E2E_BIN_DIR when it runs on this host; else this checkout's, built here with cargo.
step_robot_tools() {
    local reused=${STEP_E2E_BIN_DIR:-$ROOT/.cache/backend-e2e/bin}/step-robot target
    if [[ -n ${STEP_E2E_STEP_ROBOT:-} ]]; then
        STEP_ROBOT=$STEP_E2E_STEP_ROBOT
    elif ! $build && [[ -x $reused ]] && "$reused" --version > /dev/null 2>&1; then
        STEP_ROBOT=$reused
    else
        echo 'Building step-robot for the harness tools (STEP_E2E_STEP_ROBOT names a built one)' >&2
        (cd packages && cargo build --locked --quiet -p step-robot) ||
            { echo 'Could not build step-robot; set STEP_E2E_STEP_ROBOT to a built one' >&2; exit 2; }
        target=${CARGO_TARGET_DIR:-target}
        [[ $target == /* ]] || target=$ROOT/packages/$target
        STEP_ROBOT=$target/debug/step-robot
    fi
    [[ -x $STEP_ROBOT ]] || { echo "No step-robot at $STEP_ROBOT" >&2; exit 2; }
}
if ! $down; then step_robot_tools; fi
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

# Robot Framework and Playwright run only the browser lane, whose keyword libraries are Python.
install_robot() {
    python3 -m pip install --disable-pip-version-check --only-binary=:all: --no-deps \
        --no-compile --require-hashes --target "$1" -r scripts/e2e/robot/requirements.txt
}
# Playwright for the driver's interpreter (CPython 3.11, Linux x86_64), shared with portal-browser.
install_browser() {
    python3 -m pip install --disable-pip-version-check --only-binary=:all: --no-deps \
        --no-compile --require-hashes --python-version 3.11 --implementation cp \
        --platform manylinux_2_28_x86_64 --platform manylinux1_x86_64 --upgrade \
        --target "$1" -r "$battery/portal/requirements-browser.txt"
}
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
# A selection that chooses no case in any lane that ran fails the run, filtered or not.
check_selection() {
    "$STEP_ROBOT" select --require --lanes "$lanes" ${paths:+--paths "$paths"} \
        ${chosen[@]+"${chosen[@]}"} "${targets[@]/#/--target=}" --target=scripts/e2e/robot/plurality.robot "$@"
}

# Dry-run every selected lane with its own selection (step-robot, the browser lane's pending
# Python keywords included), check the harness, and fail a selection that chooses no case.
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

if $down && [[ -z ${STEP_E2E_PROJECT:-} ]]; then
    echo '--down requires an explicit STEP_E2E_PROJECT; no stack was removed' >&2
    exit 2
fi
export STEP_E2E_PROJECT=${STEP_E2E_PROJECT:-step-e2e-battery-$(id -u)-$$-$RANDOM}
[[ $STEP_E2E_PROJECT =~ ^[a-z0-9][a-z0-9_-]*$ ]] || { echo "Invalid Compose project: $STEP_E2E_PROJECT" >&2; exit 2; }
# Hold the claim through the stack start, every lane and the cleanup; run.sh inherits it.
if ! python3 scripts/e2e/project_lock.py --check "$STEP_E2E_PROJECT"; then
    exec python3 scripts/e2e/project_lock.py "$STEP_E2E_PROJECT" "$ROOT/scripts/e2e/run-battery.sh" \
        ${original[@]+"${original[@]}"}
fi
PROJECT=$STEP_E2E_PROJECT
# The base Compose file reads .devcontainer/.env; never replace a developer's own.
[[ -f .devcontainer/.env ]] || cp .devcontainer/.env.development .devcontainer/.env
OUTPUT=${STEP_E2E_OUTPUT_DIR:-$ROOT/.cache/backend-e2e/$PROJECT}
mkdir -p "$OUTPUT"
OUTPUT=$(cd -- "$OUTPUT" && pwd)
export STEP_E2E_OUTPUT_DIR=$OUTPUT
# A kept run records its project and ownership token here for --down.
retained="$OUTPUT/.battery-run"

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
    rm -f -- "$retained"
    exit 0
fi
if [[ -f $retained ]]; then
    echo "A retained battery run owns $OUTPUT; remove it with --down first" >&2
    exit 1
fi
# Compose overlays, in order: the portals' (browser lane) or the operator's, then the issuer's.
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

# The seeded background suites read BACKGROUND_SEED; the seed and its replay commands are recorded.
seed_line=$("$STEP_ROBOT" background-seed ${seed:+--seed "$seed"} \
    --record "$OUTPUT/background-seed.json") || exit 2
read -r background_seed seed_source <<< "$seed_line"
[[ -n ${background_seed:-} ]] || exit 2
echo "Background seed $background_seed ($seed_source); replay commands in $OUTPUT/background-seed.json"

# The portal overlay mounts the Robot libraries, so they exist before any Compose call.
libraries=$(mktemp -d)
trap 'rm -rf -- "$libraries"' EXIT
export STEP_E2E_ROBOT_LIBRARIES=$libraries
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
if selected browser; then
    install_robot "$libraries"
    install_browser "$libraries"
fi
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
# step-robot runs the core, plurality and stack lanes (and is built with the core tools), and
# serves the test voter credential issuer of any stack.
if selected plurality || selected stack || { $stack_lanes && [[ $credential_issuer == test ]]; }; then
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
robot_in() {
    local lane=$1 watchdog=''
    shift
    mkdir -p "$results/$lane"
    echo "Lane $lane: background seed $background_seed"
    local container="$PROJECT-robot-$lane"
    # Past the lane budget the runner (step-robot, or Robot on the browser lane) gets SIGINT
    # inside its container (tini passes it on): it stops, fails the cases left and writes its
    # output. 15 minutes later the container is killed.
    if [[ -n ${STEP_E2E_LANE_MINUTES:-} ]]; then
        (
            trap 'kill "$sleeper" 2>/dev/null; exit 0' TERM
            sleep $((STEP_E2E_LANE_MINUTES * 60)) & sleeper=$!
            wait "$sleeper"
            echo "Lane $lane used its ${STEP_E2E_LANE_MINUTES} minutes; stopping after the running case" >&2
            $DOCKER kill --signal INT "$container" > /dev/null 2>&1 || exit 0
            sleep 900 & sleeper=$!
            wait "$sleeper"
            $DOCKER kill "$container" > /dev/null 2>&1 || true
        ) &
        watchdog=$!
    fi
    # Every temporary file of the lane lives under one root inside the driver; the lane guard stops
    # the lane when free space falls under the suite minimum and removes the root at the end.
    local scratch_root="/tmp/step-e2e-$lane"
    local runner=(--entrypoint /opt/step-e2e/bin/step-robot driver)
    # The browser lane's Playwright libraries are still Python: Robot Framework runs it.
    if [[ $lane == browser ]]; then
        runner=(--volume "$libraries:/opt/robot-framework:ro" --env PYTHONPATH=/opt/robot-framework
            --entrypoint python3 driver -m robot --pythonpath .)
    else
        runner+=(--explorer "/out/robot/$lane/explorer")
    fi
    compose run --rm --no-deps --name "$container" \
        --env "TMPDIR=$scratch_root" --env "STEP_E2E_TMP_ROOT=$scratch_root" \
        --env "STEP_E2E_SUITE_MIN_FREE_MB=${STEP_E2E_SUITE_MIN_FREE_MB:-1024}" \
        --env "STEP_E2E_TMP_REPORT=${STEP_E2E_TMP_REPORT:-}" \
        --env "STEP_E2E_CREDENTIAL_ISSUER=$credential_issuer" --env "STEP_E2E_PRODUCT=$product" \
        --env "STEP_E2E_EVIDENCE_DIR=${STEP_E2E_EVIDENCE-/out/robot/$lane/evidence}" \
        "${runner[@]}" \
        --listener scripts.e2e.journeys.lane_guard.LaneGuard \
        --variable "BACKGROUND_SEED:$background_seed" --metadata "Background seed:$background_seed" \
        --outputdir "/out/robot/$lane" --runemptysuite "$@" || failed+=("$lane")
    if [[ -n $watchdog ]]; then kill "$watchdog" 2>/dev/null || true; fi
    # Robot's output.xml becomes Explorer data the same way step-robot's does.
    if [[ $lane == browser && -f $results/$lane/output.xml && ! -x $STEP_E2E_BIN_DIR/step-robot ]]; then
        echo "No $STEP_E2E_BIN_DIR/step-robot: the browser lane has no Explorer data" >&2
    elif [[ $lane == browser && -f $results/$lane/output.xml ]]; then
        compose run --rm --no-deps -T --entrypoint /opt/step-e2e/bin/step-robot driver \
            --explorer-from "/out/robot/$lane/output.xml" --explorer "/out/robot/$lane/explorer" \
            || failed+=("$lane-explorer")
    fi
}
report() {
    local outputs=() lane mode=--report-only ran=() set=pr
    for lane in core plurality stack browser; do
        [[ -f "$results/$lane/output.xml" ]] && outputs+=("$results/$lane/output.xml")
    done
    # One log and report of every lane, while Robot Framework is installed for the browser lane
    # (step-robot writes no log.html or report.html).
    if ((${#outputs[@]})) && [[ -d $libraries/robot ]]; then
        PYTHONPATH="$libraries" python3 -m robot.rebot --name 'Configuration battery' \
            --outputdir "$results/combined" --output output.xml --nostatusrc "${outputs[@]}" || true
    fi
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
        printf 'Retained %s. Remove it with: STEP_E2E_PROJECT=%s STEP_E2E_OUTPUT_DIR=%q %s --down\n' \
            "$PROJECT" "$PROJECT" "$OUTPUT" scripts/e2e/run-battery.sh
    else
        teardown || status=1
    fi
    rm -rf -- "$libraries"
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
    # Services, native trustees and B4, bootstrapped; run.sh claims the project with this token.
    # Raw startup logs can contain service credentials. finish records only the service
    # name, state, health and exit code and scans the complete results directory.
    STEP_E2E_RUN_TOKEN=$RUN_TOKEN DOCKER=$DOCKER scripts/e2e/run.sh \
        --keep --bootstrap-only --no-service-logs --skip-images --skip-build
    if selected browser; then
        compose up --detach --wait --wait-timeout 600 --no-build "${portals[@]}"
        driver_python=$(compose run --rm --no-deps -T --entrypoint python3 driver -c \
            'import sys; print("%d.%d" % sys.version_info[:2])')
        if [[ $driver_python != 3.11 ]]; then
            echo "The driver runs Python $driver_python; the browser wheels are for 3.11" >&2
            exit 1
        fi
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
    robot_in "$lane" "${args[@]}"
done
