#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Run the Robot election on an isolated 10.1 stack. Use --keep to inspect it.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
original=("$@")
keep=false down=false images=true build=true
while (($#)); do
    case "$1" in
        --suite) [[ ${2:-} == robot ]] || { echo 'Use --suite robot' >&2; exit 2; }; shift ;;
        --keep) keep=true ;;
        --down) down=true ;;
        --skip-images) images=false ;;
        --skip-build) build=false ;;
        --help|-h) echo 'run.sh [--suite robot] [--keep] [--skip-images] [--skip-build] | --down'; exit 0 ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

if $down && [[ -z ${STEP_E2E_PROJECT:-} ]]; then
    echo '--down requires an explicit STEP_E2E_PROJECT' >&2
    exit 2
fi
export STEP_E2E_PROJECT=${STEP_E2E_PROJECT:-step-robot-10-1-$(id -u)-$$-$RANDOM}
if ! python3 scripts/e2e/project_lock.py --check "$STEP_E2E_PROJECT"; then
    exec python3 scripts/e2e/project_lock.py "$STEP_E2E_PROJECT" "$root/scripts/e2e/run.sh" "${original[@]}"
fi

export STEP_E2E_IMAGE_TAG=${STEP_E2E_IMAGE_TAG:-$(git rev-parse --short=12 HEAD)}
export STEP_E2E_RUNTIME_IMAGE=${STEP_E2E_RUNTIME_IMAGE:-step-robot-10-1-cargo:$STEP_E2E_IMAGE_TAG}
export STEP_E2E_BIN_DIR=${STEP_E2E_BIN_DIR:-$root/.cache/robot-election/bin/$STEP_E2E_IMAGE_TAG}
export STEP_E2E_OUTPUT_DIR=${STEP_E2E_OUTPUT_DIR:-$root/.cache/robot-election/$STEP_E2E_PROJECT}
mkdir -p "$STEP_E2E_BIN_DIR" "$STEP_E2E_OUTPUT_DIR"
STEP_E2E_BIN_DIR=$(cd -- "$STEP_E2E_BIN_DIR" && pwd)
STEP_E2E_OUTPUT_DIR=$(cd -- "$STEP_E2E_OUTPUT_DIR" && pwd)
export STEP_E2E_UID=$(id -u) STEP_E2E_GID=$(id -g)
marker="$STEP_E2E_OUTPUT_DIR/.robot-project"
files=(-f .devcontainer/docker-compose.yml -f .devcontainer/docker-compose-robot.yml)
if [[ -n ${STEP_E2E_COMPOSE_OVERLAY:-} ]]; then files+=(-f "$STEP_E2E_COMPOSE_OVERLAY"); fi
compose() {
    docker compose -p "$STEP_E2E_PROJECT" --env-file .devcontainer/.env.development \
        --profile full --profile e2e "${files[@]}" "$@"
}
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
libraries=$(mktemp -d)
trap 'rm -rf -- "$libraries"' EXIT
python3 -m pip install --disable-pip-version-check --only-binary=:all: --no-deps \
    --no-compile --require-hashes --target "$libraries" -r scripts/e2e/robot/requirements.txt
PYTHONPATH="$libraries" python3 -m robot --dryrun --pythonpath . --output NONE --log NONE \
    --report NONE scripts/e2e/robot/plurality.robot

if $images; then compose build postgres postgres-b3 configure-minio keycloak harvest immudb; fi
if $build; then scripts/e2e/build.sh; fi
for binary in harvest windmill beat step-cli server bb_helper trustee gen_trustee_config; do
    [[ -x "$STEP_E2E_BIN_DIR/$binary" ]] || { echo "Missing $STEP_E2E_BIN_DIR/$binary" >&2; exit 1; }
done
services=(devcontainer postgres postgres-keycloak postgres-b3 minio configure-minio
          graphql-engine data-connector-agent keycloak rabbitmq immudb immudb-init
          b3 trustee1 trustee2 harvest windmill beat)
finish() {
    status=$?
    trap - EXIT
    compose ps --all --format '{{.Service}} {{.State}} {{.Health}} {{.ExitCode}}' > "$STEP_E2E_OUTPUT_DIR/services.txt" || true
    if $keep; then
        echo "Retained $STEP_E2E_PROJECT. Run STEP_E2E_PROJECT=$STEP_E2E_PROJECT scripts/e2e/run.sh --down to remove it."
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
compose up --detach --wait --wait-timeout 900 "${services[@]}"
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
compose run --rm --no-deps --volume "$libraries:/opt/robot-framework:ro" \
    --env PYTHONPATH=/opt/robot-framework driver -m robot --pythonpath . --outputdir /out/robot \
    --variable "ELECTORATE:${STEP_ROBOT_ELECTORATE:-5}" scripts/e2e/robot/plurality.robot
