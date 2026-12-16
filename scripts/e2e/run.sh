#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Run the five-ballot election and the configuration battery on one isolated 10.1 stack.
# step-robot (packages/step-robot) runs the core, plurality and stack lanes; Robot Framework
# still runs the browser lane, whose Playwright libraries are Python.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
original=("$@")
keep=false down=false images=true build=true dry_only=false nightly=false build_only=false
save_images='' load_images=''
lanes=core,plurality,stack,browser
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
        --save-images) save_images=${2:?--save-images needs a directory}; shift ;;
        --load-images) load_images=${2:?--load-images needs a directory}; images=false; shift ;;
        --skip-build) build=false ;;
        --help|-h) echo "$usage"; exit 0 ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done
selected() { [[ ",$lanes," == *",$1,"* ]]; }
for lane in ${lanes//,/ }; do
    case "$lane" in core|plurality|stack|browser) ;; *) echo "Unknown lane: $lane" >&2; exit 2 ;; esac
done
battery=scripts/e2e/robot/battery
# The product line this branch tests: scripts/e2e/product (release-10.1), unless STEP_E2E_PRODUCT
# names another. The battery's stories are shared with the OVCS branch: every lane (dry runs
# included) leaves out the cases only the other product supports (tag product:<other>), and the
# driver's libraries read the product from STEP_E2E_PRODUCT.
product=$(python3 "$battery/common/product.py") && exclusion=$(python3 "$battery/common/product.py" --exclude) ||
    { echo 'STEP_E2E_PRODUCT or scripts/e2e/product must name ovcs or release-10.1' >&2; exit 2; }
export STEP_E2E_PRODUCT=$product
filters+=(--exclude "$exclusion")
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
# Robot Framework checks the browser lane's stories, and the harness checks need no stack.
dry_run() {
    local args=()
    if selected browser; then
        while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection browser)
        PYTHONPATH="$1" python3 -m robot --dryrun --pythonpath . --output NONE --log NONE \
            --report NONE --runemptysuite "${args[@]}"
    fi
    PYTHONPATH="$1" python3 "$battery/coverage/check_harness.py"
}
# step-robot checks the lanes it runs: every keyword they reach must be ported to Rust.
# The arguments are the step-robot command, on the host or in the driver.
step_robot_dry_run() {
    local lane args
    for lane in core plurality stack; do
        selected "$lane" || continue
        args=()
        while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection "$lane")
        "$@" --dryrun --require-ported --console dotted --output NONE --runemptysuite "${args[@]}" || return 1
    done
}

if $dry_only; then
    # The host has no driver: a step-robot built for the host checks the step-robot lanes.
    host_robot=${STEP_E2E_STEP_ROBOT:-packages/target/debug/step-robot}
    if [[ ! -x $host_robot ]]; then
        echo "Missing $host_robot: build it with (cd packages && cargo build --locked" \
            "-p step-robot), or set STEP_E2E_STEP_ROBOT to a step-robot for this host." >&2
        exit 1
    fi
    libraries=$(mktemp -d)
    trap 'rm -rf -- "$libraries"' EXIT
    install_robot "$libraries"
    dry_run "$libraries"
    step_robot_dry_run "$host_robot"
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
read -r background_seed seed_source < <(python3 scripts/e2e/background_seed.py ${seed:+--seed "$seed"} \
    --record "$STEP_E2E_OUTPUT_DIR/background-seed.json") || exit 2
[[ -n ${background_seed:-} ]] || exit 2
echo "Background seed $background_seed ($seed_source); replay commands in $STEP_E2E_OUTPUT_DIR/background-seed.json"
marker="$STEP_E2E_OUTPUT_DIR/.robot-project"
files=(-f .devcontainer/docker-compose.yml -f .devcontainer/docker-compose-robot.yml)
if [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then files+=(-f "$STEP_E2E_COMPOSE_OVERLAY"); fi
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
    # A configuration Compose cannot read (an overlay's required variable unset) makes down
    # fall back to the project named in .devcontainer/.env and remove that stack's volumes.
    if ! compose config --quiet > /dev/null; then
        echo "Compose cannot read the configuration of $STEP_E2E_PROJECT; nothing was removed" >&2
        return 1
    fi
    compose down --volumes --remove-orphans --timeout 20 && rm -f -- "$marker"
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
install_robot "$libraries"
dry_run "$libraries"
if selected browser && [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then install_browser "$libraries"; fi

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
# step-robot runs the core, plurality and stack lanes and turns the browser lane's output into
# Explorer data; it is built with the battery's tools.
step_robot_lanes=false
for lane in core plurality stack; do if selected "$lane"; then step_robot_lanes=true; fi; done
if $step_robot_lanes && [[ ! -x "$STEP_E2E_BIN_DIR/step-robot" ]]; then
    echo "Missing $STEP_E2E_BIN_DIR/step-robot, which runs the core, plurality and stack lanes;" \
        "build it (run.sh without --skip-build)." >&2
    exit 1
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
    mkdir -p "$results/$lane"
    echo "Lane $lane: background seed $background_seed"
    local container="$STEP_E2E_PROJECT-robot-$lane"
    # Past the lane budget the runner (step-robot, or Robot on the browser lane) gets SIGINT
    # inside its container (tini passes it on): it stops, fails the cases left and writes its
    # output. 15 minutes later the container is killed.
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
    local runner=(--entrypoint /opt/step-e2e/bin/step-robot "$service" --explorer "/out/robot/$lane/explorer")
    # The browser lane's Playwright libraries are still Python: Robot Framework runs it.
    if [[ $lane == browser ]]; then
        runner=(--volume "$libraries:/opt/robot-framework:ro" --env PYTHONPATH=/opt/robot-framework
            "$service" -m robot --pythonpath .)
    fi
    compose run --rm --no-deps --name "$container" ${lane_env[@]+"${lane_env[@]}"} \
        --env "TMPDIR=$scratch_root" --env "STEP_E2E_TMP_ROOT=$scratch_root" \
        --env "STEP_E2E_SUITE_MIN_FREE_MB=${STEP_E2E_SUITE_MIN_FREE_MB:-1024}" \
        --env "STEP_E2E_TMP_REPORT=${STEP_E2E_TMP_REPORT:-}" \
        --env "STEP_E2E_EVIDENCE_DIR=${STEP_E2E_EVIDENCE-/out/robot/$lane/evidence}" \
        --env "STEP_E2E_PRODUCT=$product" "${runner[@]}" \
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
    report
    if ((${#failed[@]})); then
        echo "Failed: ${failed[*]}" >&2
        ((status)) || status=1
    fi
    if $keep; then
        printf 'Retained %s. To remove: STEP_E2E_OUTPUT_DIR=%q STEP_E2E_PROJECT=%q scripts/e2e/run.sh --down\n' \
            "$STEP_E2E_PROJECT" "$STEP_E2E_OUTPUT_DIR" "$STEP_E2E_PROJECT"
    else
        teardown > "$STEP_E2E_OUTPUT_DIR/down.log" 2>&1 || status=1
    fi
    rm -rf -- "$libraries"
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
if selected plurality; then
    stack_ready plurality || exit 1
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection plurality)
    robot_in driver plurality "${args[@]}"
fi
if selected stack; then
    stack_ready stack || exit 1
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection stack)
    robot_in driver stack "${args[@]}"
fi
if selected browser; then
    if [[ -z ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then
        echo 'Browser lane skipped: set STEP_E2E_COMPOSE_OVERLAY to the portal overlay.'
    else
        stack_ready browser || exit 1
        args=()
        while IFS= read -r arg; do args+=("$arg"); done < <(lane_selection browser)
        robot_in "${STEP_E2E_BROWSER_DRIVER:-driver}" browser "${args[@]}"
    fi
fi
