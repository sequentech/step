#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Build the backend binaries for the backend E2E stack. They are compiled in
# the same bookworm cargo-packages image the stack runs them in, so the host's
# glibc does not matter.
#
# STEP_E2E_COVERAGE=1     instrument the workspace crates for source-based coverage
#                         (scripts/e2e/coverage-rustc); uses a coverage/ tree in the
#                         cargo target and defaults the output to bin-coverage
# STEP_E2E_RUNTIME_IMAGE  image to build in (default step-backend-e2e-cargo-packages:local)
# STEP_E2E_BIN_DIR        output directory (default .cache/backend-e2e/bin); builds
#                         into one directory take turns (flock) and replace each
#                         binary with a rename, so stacks may run from it meanwhile
# STEP_E2E_CARGO_TARGET   cargo target dir: a docker volume name or an absolute
#                         host path (default volume step-e2e-cargo-target)
# STEP_E2E_CARGO_HOME     registry/git cache: a volume name or an absolute host
#                         path (default volume step-e2e-cargo-home)
# STEP_E2E_BINARIES       all (default), debug (windmill, beat, harvest,
#                         messaging-webhooks, step-cli), release (trustee, b4v6)
#                         or battery (step-robot and the configuration battery's
#                         native tools listed in
#                         scripts/e2e/robot/battery/common/core-tools.txt, dev
#                         profile); CI builds the sets on separate runners
# CARGO_BUILD_JOBS        parallel rustc jobs (default: all cores)
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
IMAGE=${STEP_E2E_RUNTIME_IMAGE:-step-backend-e2e-cargo-packages:local}
COVERAGE=${STEP_E2E_COVERAGE:-0}
BINARIES=${STEP_E2E_BINARIES:-all}
case "$BINARIES" in all | debug | release | battery) ;; *) echo 'STEP_E2E_BINARIES must be all, debug, release or battery' >&2; exit 2 ;; esac
[[ "$COVERAGE" == [01] ]] || { echo 'STEP_E2E_COVERAGE must be 0 or 1' >&2; exit 2; }
if [[ "$BINARIES" == battery && "$COVERAGE" == 1 ]]; then
    echo 'The battery tools are not instrumented; build them with STEP_E2E_COVERAGE=0' >&2
    exit 2
fi
default_bin=$ROOT/.cache/backend-e2e/bin
[[ "$COVERAGE" == 1 ]] && default_bin+=-coverage
BIN_DIR=${STEP_E2E_BIN_DIR:-$default_bin}
TARGET=${STEP_E2E_CARGO_TARGET:-step-e2e-cargo-target}
CARGO_CACHE=${STEP_E2E_CARGO_HOME:-step-e2e-cargo-home}
DOCKER=${DOCKER:-docker}

mkdir -p "$BIN_DIR"
BIN_DIR=$(cd -- "$BIN_DIR" && pwd)
# Stacks bind-mount this directory, possibly while another run rebuilds it.
# Fixed descriptors support Bash 3.2; preserve the launcher's inherited project lock.
if [[ "${STEP_E2E_PROJECT_LOCK_FD:-}" == 9 ]]; then
    exec 8>>"$BIN_DIR/.build.lock"
    build_lock=8
else
    exec 9>>"$BIN_DIR/.build.lock"
    build_lock=9
fi
if ! flock --nonblock "$build_lock"; then
    echo "Waiting for another backend E2E build into $BIN_DIR" >&2
    flock "$build_lock"
fi
STAGING=$BIN_DIR/.staging
rm -rf "$STAGING"
mkdir "$STAGING"
if [[ "$CARGO_CACHE" == /* ]]; then
    mkdir -p "$CARGO_CACHE/registry" "$CARGO_CACHE/git"
    registry="$CARGO_CACHE/registry"
    git_cache="$CARGO_CACHE/git"
else
    registry="$CARGO_CACHE-registry"
    git_cache="$CARGO_CACHE-git"
fi
[[ "$TARGET" == /* ]] && mkdir -p "$TARGET"

# Backend-only and UI journeys do not depend on the private runner.
robot=false
if [[ $BINARIES == battery || ( $BINARIES != release && ${STEP_E2E_SUITE:-journeys} != journeys ) ]]; then
    robot=true
    # Resolve the private runner on the host. Docker only sees a read-only,
    # separate Cargo home with the locked sources, outside the shared CI cache.
    (cd "$ROOT" && CARGO_HOME="$PWD/.cache/robot-election/runner-cargo" CARGO_NET_GIT_FETCH_WITH_CLI=true \
        cargo fetch --locked --manifest-path packages/step-robot/Cargo.toml)
fi

# The dev profile matches the devcontainer's cargo-watch builds. The trustees
# and B4 run release builds there too, and so they do here.
$DOCKER run --rm \
    --volume "$ROOT:/workspaces/step:ro" \
    --volume "$TARGET:/cargo-target" \
    --volume "$registry:/usr/local/cargo/registry" \
    --volume "$git_cache:/usr/local/cargo/git" \
    --volume "$STAGING:/out" \
    --workdir /workspaces/step/packages \
    --env STEP_E2E_COVERAGE="$COVERAGE" \
    --env STEP_E2E_BINARIES="$BINARIES" \
    --env BUILD_ROBOT="$robot" \
    --env CARGO_INCREMENTAL=0 \
    --env CARGO_PROFILE_DEV_DEBUG=line-tables-only \
    --env CARGO_TERM_COLOR=never \
    --env RUSTFLAGS=-Awarnings \
    --env CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-}" \
    --env OUT_UID="$(id -u)" \
    --env OUT_GID="$(id -g)" \
    "$IMAGE" bash -euo pipefail -c '
        [[ -n "$CARGO_BUILD_JOBS" ]] || unset CARGO_BUILD_JOBS
        export CARGO_TARGET_DIR=/cargo-target
        if [[ "$STEP_E2E_COVERAGE" == 1 ]]; then
            # Cargo fingerprints neither the wrapper nor its flags: keep instrumented
            # artifacts apart and start over whenever the wrapper changes.
            export CARGO_TARGET_DIR=/cargo-target/coverage
            export RUSTC_WORKSPACE_WRAPPER=/workspaces/step/scripts/e2e/coverage-rustc
            stamp=$(sha256sum < "$RUSTC_WORKSPACE_WRAPPER")
            [[ "$(cat "$CARGO_TARGET_DIR/.wrapper" 2>/dev/null)" == "$stamp" ]] || rm -rf "$CARGO_TARGET_DIR"
            mkdir -p "$CARGO_TARGET_DIR"
            printf "%s\n" "$stamp" > "$CARGO_TARGET_DIR/.wrapper"
        fi
        build() { echo "::group::cargo build $*"; cargo build --locked "$@"; echo "::endgroup::"; }
        if "$BUILD_ROBOT"; then
            (cd /workspaces/step && CARGO_HOME=/workspaces/step/.cache/robot-election/runner-cargo \
                cargo build --frozen --manifest-path packages/step-robot/Cargo.toml --bin step-robot)
            install -m 0755 "$CARGO_TARGET_DIR/debug/step-robot" /out/step-robot
        fi
        if [[ "$STEP_E2E_BINARIES" == battery ]]; then
            # One line per package: <package> <features or -> <name>[,<name>...];
            # bin:<name> is a binary of the package, any other name an example.
            while read -r package features names; do
                [[ -z "$package" || "$package" == \#* ]] && continue
                flags=(-p "$package")
                [[ "$features" == - ]] || flags+=(--features "$features")
                IFS=, read -r -a listed <<< "$names"
                for name in "${listed[@]}"; do
                    if [[ "$name" == bin:* ]]; then flags+=(--bin "${name#bin:}"); else flags+=(--example "$name"); fi
                done
                build "${flags[@]}"
                for name in "${listed[@]}"; do
                    if [[ "$name" == bin:* ]]; then
                        install -m 0755 "$CARGO_TARGET_DIR/debug/${name#bin:}" "/out/${name#bin:}"
                    else
                        install -m 0755 "$CARGO_TARGET_DIR/debug/examples/$name" "/out/$name"
                    fi
                done
            done < /workspaces/step/scripts/e2e/robot/battery/common/core-tools.txt
            # The PC-08 importer turns the browser lane'"'"'s Voting Portal capture into Explorer data.
            build -p e2e --example step-record-pc08
            install -m 0755 "$CARGO_TARGET_DIR/debug/examples/step-record-pc08" /out/step-record-pc08
            chown "$OUT_UID:$OUT_GID" /out/*
            exit 0
        fi
        if [[ "$STEP_E2E_BINARIES" != release ]]; then
            # One Cargo call: separate package selections unify features
            # differently and recompile the crates the four share.
            build -p windmill -p harvest -p messaging-webhooks -p step-cli \
                --bin main --bin beat --bin harvest --bin messaging-webhooks --bin step-cli
            install -m 0755 "$CARGO_TARGET_DIR/debug/main" /out/windmill
            install -m 0755 "$CARGO_TARGET_DIR/debug/beat" /out/beat
            install -m 0755 "$CARGO_TARGET_DIR/debug/harvest" /out/harvest
            install -m 0755 "$CARGO_TARGET_DIR/debug/messaging-webhooks" /out/messaging-webhooks
            install -m 0755 "$CARGO_TARGET_DIR/debug/step-cli" /out/step-cli
        fi
        if [[ "$STEP_E2E_BINARIES" != debug ]]; then
            build --release -p trustee --bin trustee
            build --manifest-path wbraid/Cargo.toml --release -p b4 --features postgres --bin b4v6
            install -m 0755 "$CARGO_TARGET_DIR/release/b4v6" /out/b4v6
            install -m 0755 "$CARGO_TARGET_DIR/release/trustee" /out/trustee
        fi
        chown "$OUT_UID:$OUT_GID" /out/*
    '
# Same-directory renames: a service starting now executes a complete old or new
# binary, and running services keep the inode they already executed.
mv -f -- "$STAGING"/* "$BIN_DIR/"
echo "Backend E2E binaries are in $BIN_DIR"
