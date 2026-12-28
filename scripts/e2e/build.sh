#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Build the 10.1 service and driver binaries, step-robot and the battery's
# release-crate examples, in their runtime image. --core-only builds just step-robot
# and the examples.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
: "${STEP_E2E_BIN_DIR:?}" "${STEP_E2E_RUNTIME_IMAGE:?}"
services=true
case "${1:-}" in
    --core-only) services=false ;;
    '') ;;
    *) echo 'build.sh [--core-only]' >&2; exit 2 ;;
esac
cache=${STEP_E2E_CARGO_CACHE:-$root/.cache/robot-election/cargo}
mkdir -p "$STEP_E2E_BIN_DIR" "$cache"/{target,registry,git}
cache=$(cd -- "$cache" && pwd)
# One build per binary directory at a time. macOS has no flock: there a lock directory
# serves, and a run killed with SIGKILL leaves it behind for removal by hand.
lock=''
if command -v flock > /dev/null; then
    exec 8>"$STEP_E2E_BIN_DIR/.build.lock"
    flock 8
else
    lock="$STEP_E2E_BIN_DIR/.build.lock.d"
    until mkdir "$lock" 2> /dev/null; do
        echo "Waiting for the build holding $lock" >&2
        sleep 5
    done
fi
stage=$(mktemp -d "$STEP_E2E_BIN_DIR/.build-XXXXXX")
trap 'rm -rf -- "$stage" ${lock:+"$lock"}' EXIT

# Resolve the private runner on the host. Docker only sees a read-only,
# separate Cargo home with the locked sources, outside the shared CI cache.
(cd "$root" && CARGO_HOME="$PWD/.cache/robot-election/runner-cargo" CARGO_NET_GIT_FETCH_WITH_CLI=true \
    cargo fetch --locked --manifest-path packages/step-robot/Cargo.toml)

# Cargo must run from packages/ so it finds packages/.cargo/config.toml and the
# release lock file stays exactly as committed.
docker run --rm --user "$(id -u):$(id -g)" --workdir /workspaces/step/packages \
    --volume "$root:/workspaces/step:ro" --volume "$stage:/out" \
    --volume "$cache/target:/target" --volume "$cache/registry:/usr/local/cargo/registry" \
    --volume "$cache/git:/usr/local/cargo/git" \
    --env HOME=/tmp --env CARGO_TARGET_DIR=/target --env CARGO_INCREMENTAL=0 \
    --env CARGO_PROFILE_DEV_DEBUG=0 --env CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
    --env SERVICES="$services" \
    "$STEP_E2E_RUNTIME_IMAGE" bash -euc '
        tools=/workspaces/step/scripts/e2e/robot/battery/common/core-tools.txt
        while read -r package features examples; do
            [[ -z $package || $package == \#* ]] && continue
            flags=(--locked -p "$package")
            [[ $features == - ]] || flags+=(--features "$features")
            IFS=, read -r -a names <<< "$examples"
            for name in "${names[@]}"; do
                if [[ $name == bin:* ]]; then flags+=(--bin "${name#bin:}"); else flags+=(--example "$name"); fi
            done
            cargo build "${flags[@]}"
            for name in "${names[@]}"; do
                if [[ $name == bin:* ]]; then
                    install "/target/debug/${name#bin:}" "/out/${name#bin:}"
                else
                    install "/target/debug/examples/$name" "/out/$name"
                fi
            done
        done < "$tools"
        # step-robot runs every lane and the harness tools. Its own Cargo call, so its
        # dependencies do not change the services'"'"' features.
        (cd /workspaces/step && CARGO_HOME=/workspaces/step/.cache/robot-election/runner-cargo \
            cargo build --frozen --manifest-path packages/step-robot/Cargo.toml --bin step-robot)
        install /target/debug/step-robot /out/step-robot
        $SERVICES || exit 0
        # The PC-08 importer turns the browser lane'"'"'s Voting Portal capture into Explorer data.
        cargo build --locked -p e2e --example step-record-pc08
        install /target/debug/examples/step-record-pc08 /out/step-record-pc08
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
shopt -s nullglob
built=("$stage"/*)
((${#built[@]} == 0)) || mv -f -- "${built[@]}" "$STEP_E2E_BIN_DIR/"
