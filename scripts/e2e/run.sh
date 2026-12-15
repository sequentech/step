#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Run an election scenario or the Robot battery on one isolated 10.1 stack.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
original=("$@")
keep=false down=false images=true build=true dry_only=false nightly=false build_only=false native=false
save_images='' load_images='' native_case='' replay_to='' inspect_admin=false admin_case='' branding_case='' layout_case='' cast_case=''
lanes=core,plurality,stack,browser
filters=() includes=() paths='' seed='' chosen=()
usage='run.sh [--suite robot|rust-plurality|rust-revote-contract|rust-revote-stack|rust-pc08-browser|rust-event-contracts|rust-import-checks|rust-mayoral|rust-ballot-service|rust-event-branding|rust-ballot-layout|rust-ballot-behaviour|rust-admin-forms|rust-cast-dialogs] [--lanes core,plurality,stack,browser] [--paths DIR|SUITE.robot,...]
       [--include TAG] [--exclude TAG] [--test NAME] [--seed N] [--nightly] [--keep] [--replay-to imported|ceremony|open|cast|tally] [--inspect-admin-replay] [--admin-case ID] [--branding-case ID] [--layout-case ID] [--cast-case PC-01] [--skip-images]
       [--skip-build] [--build-only] [--save-images DIR] [--load-images DIR] [--dry-run-only] | --down'
while (($#)); do
    case "$1" in
        --suite)
            case "${2:-}" in
                robot) native=false; native_case='' ;;
                rust-plurality|rust-revote-contract|rust-revote-stack|rust-pc08-browser|rust-event-contracts|rust-import-checks|rust-mayoral|rust-ballot-service|rust-event-branding|rust-ballot-layout|rust-ballot-behaviour|rust-admin-forms|rust-cast-dialogs) native=true; native_case=$2 ;;
                *) echo 'Use --suite robot, rust-plurality, rust-revote-contract, rust-revote-stack, rust-pc08-browser, rust-event-contracts, rust-import-checks, rust-mayoral, rust-ballot-service, rust-event-branding, rust-ballot-layout, rust-ballot-behaviour, rust-admin-forms or rust-cast-dialogs' >&2; exit 2 ;;
            esac
            shift ;;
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
        --cast-case) cast_case=${2:?--cast-case needs an id}; shift ;;
        --layout-case) layout_case=${2:?--layout-case needs an id}; shift ;;
        --branding-case) branding_case=${2:?--branding-case needs an id}; shift ;;
        --admin-case) admin_case=${2:?--admin-case needs an id}; shift ;;
        --inspect-admin-replay) inspect_admin=true ;;
        --replay-to) replay_to=${2:?--replay-to needs a checkpoint}; shift ;;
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
if [[ -n $replay_to ]]; then
    if [[ $native_case != rust-plurality || -n ${CI:-} || -n ${GITHUB_ACTIONS:-} ]] || ! $keep || $down || $build_only; then
        echo 'Replay requires a local --suite rust-plurality --keep run outside CI.' >&2
        exit 2
    fi
    case "$replay_to" in
        imported|ceremony|open|cast|tally) ;;
        *) echo 'Unknown replay checkpoint' >&2; exit 2 ;;
    esac
fi
if $inspect_admin && { [[ $replay_to != imported || -n ${STEP_E2E_COMPOSE_OVERLAY:-} || -n ${STEP_E2E_EXTRA_SERVICES+set} ]]; }; then
    echo 'Admin inspection requires the local imported replay with its own private overlay.' >&2
    exit 2
fi
if [[ $native_case == rust-event-branding || $native_case == rust-ballot-layout || $native_case == rust-ballot-behaviour || $native_case == rust-admin-forms || $native_case == rust-cast-dialogs ]]; then
    if [[ -n ${CI:-} || -n ${GITHUB_ACTIONS:-} || -n ${STEP_E2E_COMPOSE_OVERLAY:-} || -n ${STEP_E2E_EXTRA_SERVICES+set} ]] || $keep || $down || $build_only; then
        echo 'Native voting portal cases require a fresh local stack with its private browser overlay.' >&2
        exit 2
    fi
fi
if [[ -n $admin_case && ( $native_case != rust-admin-forms || ! $admin_case =~ ^admin-((event|contest)-[1-8]|election-[1-5]|candidate-[1-3]|area-1|tenant-[1-6])$ ) ]]; then
    echo 'Choose a known admin form case with --suite rust-admin-forms' >&2
    exit 2
fi
if [[ $native_case == rust-event-branding ]]; then
    case "$branding_case" in
        ''|branding-event-logo|branding-platform-logo|branding-blank-logo|branding-page-title|branding-event-icon|branding-platform-icon|branding-blank-icon|branding-event-css|branding-default-css) ;;
        *) echo 'Unknown native branding case' >&2; exit 2 ;;
    esac
elif [[ -n $branding_case ]]; then
    echo '--branding-case is only for the native event branding suite.' >&2
    exit 2
fi
if [[ $native_case == rust-ballot-layout ]]; then
    case "$layout_case" in
        ''|P1a|P1b|P2a|P2b|P3a|P3b|P4a|P4b|P5a|P5b|P6a|P6b|P6c|P7a|P7b|P9a|P9b|P9c|P10a|P10b|P11a|P11b|P12a|P12b|P13a|P13b|P14a|P14b|P15a|P15b|P16a|P16b|P17a|P17b|K1a|K1b|P18a|P18b|P19a|P19b|P20a|P20b|P20c|P21a|P21b|P22a|P22b|S1a|S1b|S2) ;;
        *) echo 'Unknown native ballot layout case' >&2; exit 2 ;;
    esac
elif [[ -n $layout_case ]]; then
    echo '--layout-case is only for the native ballot layout suite.' >&2
    exit 2
fi
if [[ $native_case == rust-cast-dialogs ]]; then
    case "$cast_case" in
        ''|PC-01|PC-02|PC-03|PC-04|PC-05|PC-06|PC-07|PC-08a|PC-08b|PC-04c|PC-07c) ;;
        *) echo 'Unknown native cast-dialog case; use rust-pc08-browser for PC-08.' >&2; exit 2 ;;
    esac
elif [[ -n $cast_case ]]; then
    echo '--cast-case is only for the native cast-dialog suite.' >&2
    exit 2
fi
if $native; then
    if [[ -n $paths || ${#filters[@]} -ne 0 || ${#includes[@]} -ne 0 ]] || $nightly || $dry_only; then
        echo 'A native suite runs a fixed story; Robot filters do not apply.' >&2
        exit 2
    fi
    lanes=plurality
fi
selected() { [[ ",$lanes," == *",$1,"* ]]; }
for lane in ${lanes//,/ }; do
    case "$lane" in core|plurality|stack|browser) ;; *) echo "Unknown lane: $lane" >&2; exit 2 ;; esac
done
battery=scripts/e2e/robot/battery
suites=(scripts/e2e/robot/plurality.robot "$battery")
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
dry_run() {
    PYTHONPATH="$1" python3 -m robot --dryrun --pythonpath . --output NONE --log NONE \
        --report NONE --name 'Dry run' "${suites[@]}"
    PYTHONPATH="$1" python3 "$battery/coverage/check_harness.py"
}

if $dry_only; then
    libraries=$(mktemp -d)
    trap 'rm -rf -- "$libraries"' EXIT
    install_robot "$libraries"
    dry_run "$libraries"
    PYTHONPATH="$libraries" python3 "$battery/coverage/coverage.py" --report-only \
        --report-dir "${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/dry-run}/coverage"
    exit 0
fi

if $down && [[ -z ${STEP_E2E_PROJECT:-} ]]; then
    echo '--down requires an explicit STEP_E2E_PROJECT' >&2
    exit 2
fi
export STEP_E2E_PROJECT=${STEP_E2E_PROJECT:-step-robot-10-1-$(id -u)-$$-$RANDOM}
if ! python3 scripts/e2e/project_lock.py --check "$STEP_E2E_PROJECT"; then
    exec python3 scripts/e2e/project_lock.py "$STEP_E2E_PROJECT" "$root/scripts/e2e/run.sh" ${original[@]+"${original[@]}"}
fi

# Uncommitted changes get their own images: the tag adds a digest of them.
tree_tag() {
    python3 - <<'PYTHON'
import hashlib, subprocess

def git(*arguments):
    return subprocess.run(["git", *arguments], capture_output=True, check=True).stdout

head = git("rev-parse", "--short=12", "HEAD").decode().strip()
diff = git("diff", "HEAD", "--binary")
untracked = [n for n in git("ls-files", "-o", "--exclude-standard", "-z", "--", ".", ":!.cache").split(b"\0") if n]
if not diff and not untracked:
    print(head)
else:
    digest = hashlib.sha256(diff)
    for name in untracked:
        digest.update(name + b"\0")
        with open(name, "rb") as file:
            digest.update(file.read())
    print(f"{head}-dirty-{digest.hexdigest()[:12]}")
PYTHON
}
export STEP_E2E_IMAGE_TAG=${STEP_E2E_IMAGE_TAG:-$(tree_tag)}
export STEP_E2E_RUNTIME_IMAGE=${STEP_E2E_RUNTIME_IMAGE:-step-robot-10-1-cargo:$STEP_E2E_IMAGE_TAG}
export STEP_E2E_BIN_DIR=${STEP_E2E_BIN_DIR:-$root/.cache/robot-election/bin/$STEP_E2E_IMAGE_TAG}
export STEP_E2E_OUTPUT_DIR=${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/$STEP_E2E_PROJECT}
mkdir -p "$STEP_E2E_BIN_DIR" "$STEP_E2E_OUTPUT_DIR"
STEP_E2E_BIN_DIR=$(cd -- "$STEP_E2E_BIN_DIR" && pwd)
STEP_E2E_OUTPUT_DIR=$(cd -- "$STEP_E2E_OUTPUT_DIR" && pwd)
export STEP_E2E_UID=$(id -u) STEP_E2E_GID=$(id -g)
# The seeded background suites read BACKGROUND_SEED; the seed and its replay commands are recorded.
if ! $native; then
    read -r background_seed seed_source < <(python3 scripts/e2e/background_seed.py ${seed:+--seed "$seed"} \
        --record "$STEP_E2E_OUTPUT_DIR/background-seed.json") || exit 2
    [[ -n ${background_seed:-} ]] || exit 2
    echo "Background seed $background_seed ($seed_source); replay commands in $STEP_E2E_OUTPUT_DIR/background-seed.json"
fi
marker="$STEP_E2E_OUTPUT_DIR/.robot-project"
files=(-f .devcontainer/docker-compose.yml -f .devcontainer/docker-compose-robot.yml)
if [[ $native_case == rust-pc08-browser || $native_case == rust-event-branding || $native_case == rust-ballot-layout || $native_case == rust-ballot-behaviour || $native_case == rust-admin-forms || $native_case == rust-cast-dialogs ]] || $inspect_admin; then
    STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-native-pc08.yml
fi
if [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then files+=(-f "$STEP_E2E_COMPOSE_OVERLAY"); fi
if $inspect_admin || [[ $native_case == rust-admin-forms ]]; then files+=(-f .devcontainer/docker-compose-native-admin-replay.yml); fi
# Overlay services mount the Robot libraries, so they exist before any Compose call.
libraries=$(mktemp -d)
trap 'rm -rf -- "$libraries"' EXIT
export STEP_E2E_ROBOT_LIBRARIES=$libraries
compose() {
    docker compose -p "$STEP_E2E_PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" "$@"
}
# Image builds and pulls fetch from registries and package mirrors; only they are retried, and
# only after a transient network error (scripts/e2e/transient_retry.py). Pulls may wait longer
# and spread their retries with a jitter chosen by STEP_E2E_PULL_JITTER_SEED.
retrying() {
    python3 -m scripts.e2e.transient_retry "$@"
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
# image_plan saved|buildable|pulled|plan SERVICE...: scripts/e2e/image_plan.py over the resolved
# configuration and every service the given ones depend on.
image_plan() { compose config --format json | python3 scripts/e2e/image_plan.py "$@"; }
teardown() {
    compose down --volumes --remove-orphans --timeout 20 && rm -f -- "$marker"
}
if $down; then
    [[ -f "$marker" && $(cat "$marker") == "$STEP_E2E_PROJECT" ]] || {
        echo "No retained Robot run for $STEP_E2E_PROJECT in $STEP_E2E_OUTPUT_DIR" >&2; exit 1;
    }
    teardown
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
if ! $native; then
    install_robot "$libraries"
    dry_run "$libraries"
    if selected browser && [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then install_browser "$libraries"; fi
fi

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
$build_only && exit 0
if selected browser && [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
    driver_python=$(compose run --rm --no-deps -T driver -c \
        'import sys; print("%d.%d" % sys.version_info[:2])')
    if [[ $driver_python != 3.11 ]]; then
        echo "The driver runs Python $driver_python; the browser wheels are for 3.11" >&2
        exit 1
    fi
fi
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
robot_in() {
    local service=$1 lane=$2 watchdog='' lane_env=()
    shift 2
    # The browser opens the admin portal on the origin its realm client registers for every route
    # (http://localhost:3002/*); real runs refused deep routes on 127.0.0.1:3002. Only this lane's
    # driver gets it: windmill builds event realms from the project's ADMIN_PORTAL_URL.
    if [[ $lane == browser ]]; then
        lane_env=(--env "ADMIN_PORTAL_URL=${STEP_E2E_ADMIN_PORTAL_URL:-http://localhost:3002}")
    fi
    if [[ $lane == plurality && ${STEP_E2E_RUST_PARITY:-false} == true ]]; then
        local checkpoint="$STEP_E2E_BIN_DIR/step-election-checkpoint"
        [[ -x $checkpoint ]] || { echo 'Missing Linux step-election-checkpoint binary' >&2; return 1; }
        lane_env+=(--env STEP_E2E_RUST_PARITY=true --env "STEP_E2E_BUILD_SHA=$(git rev-parse HEAD)")
    fi
    mkdir -p "$results/$lane"
    echo "Lane $lane: background seed $background_seed"
    local container="$STEP_E2E_PROJECT-robot-$lane"
    # Past the lane budget Robot gets SIGINT inside its container (tini passes it on): it stops,
    # fails the cases left and writes its output. 15 minutes later the container is killed.
    if [[ -n ${STEP_E2E_LANE_MINUTES:-} ]]; then
        (
            trap 'kill "$sleeper" 2>/dev/null; exit 0' TERM
            sleep $((STEP_E2E_LANE_MINUTES * 60)) & sleeper=$!
            wait "$sleeper"
            echo "Lane $lane used its ${STEP_E2E_LANE_MINUTES} minutes; stopping after the running case" >&2
            docker kill --signal INT "$container" > /dev/null 2>&1 || exit 0
            sleep 900 & sleeper=$!
            wait "$sleeper"
            docker kill "$container" > /dev/null 2>&1 || true
        ) &
        watchdog=$!
    fi
    # Every temporary file of the lane lives under one root inside the driver; the lane guard stops
    # the lane when free space falls under the suite minimum and removes the root at the end.
    local scratch_root="/tmp/step-e2e-$lane"
    compose run --rm --no-deps --name "$container" --volume "$libraries:/opt/robot-framework:ro" \
        --env PYTHONPATH=/opt/robot-framework ${lane_env[@]+"${lane_env[@]}"} \
        --env "TMPDIR=$scratch_root" --env "STEP_E2E_TMP_ROOT=$scratch_root" \
        --env "STEP_E2E_SUITE_MIN_FREE_MB=${STEP_E2E_SUITE_MIN_FREE_MB:-1024}" \
        --env "STEP_E2E_TMP_REPORT=${STEP_E2E_TMP_REPORT:-}" "$service" -m robot --pythonpath . \
        --listener scripts.e2e.journeys.lane_guard.LaneGuard \
        --variable "BACKGROUND_SEED:$background_seed" --metadata "Background seed:$background_seed" \
        --outputdir "/out/robot/$lane" --runemptysuite "$@" || failed+=("$lane")
    if [[ -n $watchdog ]]; then kill "$watchdog" 2>/dev/null || true; fi
}
lane_filters() {
    local tag=$1
    if ((${#includes[@]})); then
        for include in ${includes[@]+"${includes[@]}"}; do printf '%s\n' --include "${tag}AND${include}"; done
    else
        printf '%s\n' --include "$tag"
    fi
    for filter in ${filters[@]+"${filters[@]}"}; do printf '%s\n' "$filter"; done
}
report() {
    local outputs=()
    for lane in core plurality stack browser; do
        [[ -f "$results/$lane/output.xml" ]] && outputs+=("$results/$lane/output.xml")
    done
    if ((${#outputs[@]})); then
        PYTHONPATH="$libraries" python3 -m robot.rebot --name 'Configuration battery' \
            --outputdir "$results/combined" --output output.xml --nostatusrc "${outputs[@]}" || true
    fi
    local mode=--report-only ran=() set=pr
    [[ ${STEP_E2E_COVERAGE:-report} == strict ]] && mode=--strict
    $nightly && set=all
    for lane in core stack browser; do
        selected "$lane" || continue
        [[ $lane == browser && -z ${STEP_E2E_COMPOSE_OVERLAY:-} ]] && continue
        ran+=("$lane")
    done
    PYTHONPATH="$libraries" python3 "$battery/coverage/coverage.py" "$mode" \
        --require-lanes "$(IFS=,; echo "${ran[*]}")" --browser-set "$set" \
        --report-dir "$STEP_E2E_OUTPUT_DIR/coverage" ${outputs[@]+"${outputs[@]/#/--robot-output=}"} \
        || failed+=(coverage)
    python3 "$battery/coverage/scan_artifacts.py" "$STEP_E2E_OUTPUT_DIR" || failed+=(secret-scan)
    # A run the caller filtered must select at least one case in some lane that ran.
    if ((${#chosen[@]})); then
        local lane_outputs=()
        for lane in core plurality stack browser; do
            [[ -f "$results/$lane/output.xml" ]] && lane_outputs+=("$results/$lane/output.xml")
        done
        if ((${#lane_outputs[@]})); then
            PYTHONPATH="$libraries" python3 scripts/e2e/selection.py "${chosen[@]}" \
                "${targets[@]/#/--target=}" --target=scripts/e2e/robot/plurality.robot \
                "${lane_outputs[@]}" || failed+=(empty-selection)
        fi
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

finish() {
    status=$?
    trap - EXIT
    if $stack_lanes; then
        compose ps --all --format '{{.Service}} {{.State}} {{.Health}} {{.ExitCode}}' \
            > "$STEP_E2E_OUTPUT_DIR/services.txt" || true
        if (( status != 0 || ${#failed[@]} )); then
            service_health | tee -a "$STEP_E2E_OUTPUT_DIR/services.txt" || true
        fi
    fi
    if $native; then
        python3 "$battery/coverage/scan_artifacts.py" "$STEP_E2E_OUTPUT_DIR" || failed+=(secret-scan)
    else
        report
    fi
    if ((${#failed[@]})); then
        echo "Failed: ${failed[*]}" >&2
        ((status)) || status=1
    fi
    # A failed or interrupted Admin proof cannot retain a possibly modified test realm.
    if $keep && { ! $inspect_admin || ((status == 0)); }; then
        printf 'Retained %s. To remove: STEP_E2E_OUTPUT_DIR=%q STEP_E2E_PROJECT=%q scripts/e2e/run.sh --down\n' \
            "$STEP_E2E_PROJECT" "$STEP_E2E_OUTPUT_DIR" "$STEP_E2E_PROJECT"
    else
        teardown > "$STEP_E2E_OUTPUT_DIR/down.log" 2>&1 || status=1
    fi
    rm -rf -- "$libraries"
    exit "$status"
}
echo "Starting $STEP_E2E_PROJECT. Results: $STEP_E2E_OUTPUT_DIR"
printf '%s\n' "$STEP_E2E_PROJECT" > "$marker"
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if selected core; then
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_filters lane-core)
    robot_in driver core --name 'Core lane' "${args[@]}" "${targets[@]}"
fi
$stack_lanes || exit 0

pulled=()
while IFS= read -r service; do pulled+=("$service"); done < <(image_plan pulled "${started[@]}")
if ((${#pulled[@]})); then pulling --quiet "${pulled[@]}"; fi
compose up --detach --wait --wait-timeout 900 --no-build --pull never "${services[@]}" \
    ${extra_services[@]+"${extra_services[@]}"}
bootstrap() { compose run --rm --no-deps driver -m scripts.e2e.journeys.bootstrap; }
if bootstrap; then
    :
else
    status=$?
    [[ $status == 3 ]] || exit "$status"
    compose restart graphql-engine
    compose up --detach --wait --wait-timeout 300 graphql-engine
    bootstrap
fi
if $native; then
    stack_ready plurality || exit 1
    native_driver=step-election-plurality
    [[ -x "$STEP_E2E_BIN_DIR/$native_driver" && -x "$STEP_E2E_BIN_DIR/step-election-checkpoint" ]] || {
        echo 'Missing the Linux native plurality driver or tally checkpoint; rebuild the driver binaries.' >&2
        exit 1
    }
    native_timeout=10m
    native_args=("${STEP_ROBOT_ELECTORATE:-1000}")
    if [[ -n $replay_to ]]; then native_args+=(--replay-to "$replay_to"); fi
    if [[ $native_case == rust-ballot-service ]]; then native_args=(--ballot-service); native_timeout=55m; fi
    if [[ $native_case == rust-mayoral ]]; then native_args=(--mayoral); native_timeout=30m; fi
    if [[ $native_case == rust-import-checks ]]; then native_args=(--import-checks); fi
    if [[ $native_case == rust-event-contracts ]]; then
        native_args=(--event-contracts)
        native_timeout=20m
    fi
    if [[ $native_case == rust-revote-stack ]]; then native_args=(--revote-stack); native_timeout=30m; fi
    if [[ $native_case == rust-revote-contract ]]; then native_args=(--revote-contract); fi
    if [[ $native_case == rust-pc08-browser ]]; then native_args=(--pc08-browser); fi
    native_env=()
    if [[ $native_case == rust-admin-forms ]]; then
        native_timeout=40m
        native_args=(--admin-forms)
        if [[ -n $admin_case ]]; then native_args+=("$admin_case"); fi
        native_env+=(--env STEP_E2E_NATIVE_ADMIN_REPLAY=true --env STEP_E2E_NATIVE_ADMIN_FORMS=true)
    fi
    if [[ $native_case == rust-event-branding ]]; then
        native_timeout=30m
        native_args=(--event-branding)
        if [[ -n $branding_case ]]; then native_args+=("$branding_case"); fi
        native_env+=(--env STEP_E2E_NATIVE_BRANDING=true)
    elif [[ $native_case == rust-ballot-layout ]]; then
        native_timeout=30m
        native_args=(--ballot-layout)
        if [[ -n $layout_case ]]; then native_args+=("$layout_case"); fi
        native_env+=(--env STEP_E2E_NATIVE_LAYOUT=true)
    elif [[ $native_case == rust-ballot-behaviour ]]; then
        native_timeout=30m
        native_args=(--ballot-behaviour)
        native_env+=(--env STEP_E2E_NATIVE_BEHAVIOUR=true)
    elif [[ $native_case == rust-cast-dialogs ]]; then
        native_timeout=30m
        native_args=(--cast-dialogs)
        if [[ -n $cast_case ]]; then native_args+=("$cast_case"); fi
        native_env+=(--env STEP_E2E_NATIVE_CAST_DIALOGS=true)
    fi
    if $inspect_admin; then native_env+=(--env STEP_E2E_NATIVE_ADMIN_REPLAY=true); fi
    compose run --rm --no-deps --entrypoint /usr/bin/timeout \
        --env "STEP_E2E_SEED_FLAG=$seed" --env "STEP_ROBOT_BACKGROUND_SEED=${STEP_ROBOT_BACKGROUND_SEED:-}" \
        ${native_env[@]+"${native_env[@]}"} --env STEP_E2E_NATIVE_PLURALITY=true --env "STEP_E2E_BUILD_SHA=$(git rev-parse HEAD)" \
        driver --kill-after=30s "$native_timeout" "/opt/step-e2e/bin/$native_driver" "${native_args[@]}"
    exit 0
fi
if selected plurality; then
    stack_ready plurality || exit 1
    plain=(${filters[@]+"${filters[@]}"})
    for include in ${includes[@]+"${includes[@]}"}; do plain+=(--include "$include"); done
    robot_in driver plurality ${plain[@]+"${plain[@]}"} \
        --variable "ELECTORATE:${STEP_ROBOT_ELECTORATE:-5}" scripts/e2e/robot/plurality.robot
fi
if selected stack; then
    stack_ready stack || exit 1
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_filters lane-stack)
    robot_in driver stack --name 'Stack lane' "${args[@]}" "${targets[@]}"
fi
if selected browser; then
    if [[ -z ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
        echo 'Browser lane skipped: set STEP_E2E_COMPOSE_OVERLAY to the portal overlay.'
    else
        stack_ready browser || exit 1
        scope='lane-browserANDpr'
        $nightly && scope='lane-browser'
        args=()
        while IFS= read -r arg; do args+=("$arg"); done < <(lane_filters "$scope")
        robot_in "${STEP_E2E_BROWSER_DRIVER:-driver}" browser --name 'Browser lane' "${args[@]}" "${targets[@]}"
    fi
fi
