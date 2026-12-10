#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Build the 10.1 service and driver binaries in their runtime image.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
: "${STEP_E2E_BIN_DIR:?}" "${STEP_E2E_RUNTIME_IMAGE:?}"
cache=${STEP_E2E_CARGO_CACHE:-$root/.cache/robot-election/cargo}
mkdir -p "$STEP_E2E_BIN_DIR" "$cache"/{target,registry,git}
cache=$(cd -- "$cache" && pwd)
exec 8>"$STEP_E2E_BIN_DIR/.build.lock"
flock 8
stage=$(mktemp -d "$STEP_E2E_BIN_DIR/.build-XXXXXX")
trap 'rm -rf -- "$stage"' EXIT

docker run --rm --user "$(id -u):$(id -g)" --workdir /workspaces/step/packages \
    --volume "$root:/workspaces/step:ro" --volume "$stage:/out" \
    --volume "$cache/target:/target" --volume "$cache/registry:/usr/local/cargo/registry" \
    --volume "$cache/git:/usr/local/cargo/git" \
    --env HOME=/tmp --env CARGO_TARGET_DIR=/target --env CARGO_INCREMENTAL=0 \
    --env CARGO_PROFILE_DEV_DEBUG=0 --env CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
    "$STEP_E2E_RUNTIME_IMAGE" bash -euc '
        cargo build --locked -p harvest -p windmill -p step-cli -p immu-board -p b3 \
            --features b3/server,b3/sqlcopy --bin harvest --bin main --bin beat \
            --bin step-cli --bin bb_helper --bin server
        for binary in harvest beat step-cli bb_helper server; do
            install "/target/debug/$binary" "/out/$binary"
        done
        install /target/debug/main /out/windmill
        cargo build --locked --release -p braid --bin main --bin gen_trustee_config
        install /target/release/main /out/trustee
        install /target/release/gen_trustee_config /out/gen_trustee_config
    '
mv -f -- "$stage"/* "$STEP_E2E_BIN_DIR/"
