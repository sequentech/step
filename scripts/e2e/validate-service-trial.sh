#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Explicit Linux-only trial. No CI activation, cache publishing or stack reuse.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
[[ $# == 0 && $(uname -s) == Linux ]] || { echo 'Run without arguments on a disposable Linux Docker host.' >&2; exit 2; }
[[ -z ${STEP_E2E_COMPOSE_OVERLAY:-} && -z ${STEP_E2E_IMAGES:-} && -z ${STEP_E2E_BUILD_CACHE_WRITE:-} ]] ||
    { echo 'The trial requires default services and no registry writes.' >&2; exit 2; }
sha=$(git rev-parse HEAD)
check_source() {
    [[ $(git rev-parse HEAD) == "$sha" && -z $(git status --porcelain --untracked-files=normal) ]] ||
        { echo 'Use one clean, unchanged checkout.' >&2; exit 1; }
}
check_source
mkdir -p .cache/backend-e2e
root=$(mktemp -d "$PWD/.cache/backend-e2e/ovcs-trial.XXXXXXXX")
export STEP_E2E_BIN_DIR="$root/bin"
unset STEP_E2E_PROJECT STEP_E2E_RUN_TOKEN STEP_E2E_PORTS STEP_E2E_COVERAGE STEP_E2E_BINARIES STEP_E2E_RUNTIME_IMAGE
echo "Trial $sha: $root"
STEP_E2E_OUTPUT_DIR="$root/build" scripts/e2e/run.sh --suite rust-event-contracts --build-only
status=0
for lane in event-contracts election-contracts import-checks voting-checks access-checks; do
    check_source
    STEP_E2E_OUTPUT_DIR="$root/results/$lane" scripts/e2e/run.sh --suite "rust-$lane" --skip-images --skip-build || status=1
done
check_source
"$STEP_E2E_BIN_DIR/step-native-coverage" --service-trial "$root/results" "$sha" || status=1
node packages/election-test-explorer/index.mjs export "$root/results" "$root/report"
python3 scripts/e2e/robot/battery/coverage/scan_artifacts.py "$root/report"
echo "Private trial report: $root/report/index.html"
exit "$status"
