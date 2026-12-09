#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
#
# Build the browser renderer into pkg/, which is committed (Meta #15597).
#
# The Election Architect previews report templates with this WASM, and the
# EMS builds the Architect from the pinned step's packages/ without a Rust or
# wasm-bindgen toolchain and without fetching crates. Committing the output,
# like the admin portal's sequent-core tgz files, keeps that build unchanged.
#
#   build-pkg.sh          rebuild pkg/ and its source digest
#   build-pkg.sh --check  fail when pkg/ was built from other sources
#
# Needs rustc 1.96 with wasm32-unknown-unknown and wasm-bindgen 0.2.104.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$HERE"

digest() {
    # Everything the WASM is built from, by path and content.
    find Cargo.toml Cargo.lock src catalog/v1 catalog/ovcs -type f -print0 \
        | LC_ALL=C sort -z \
        | xargs -0 sha256sum \
        | sha256sum | cut -d' ' -f1
}

if [ "${1:-}" = "--check" ]; then
    want="$(digest)"
    have="$(cat pkg/SOURCE_SHA256 2>/dev/null || true)"
    for file in sequent_template_renderer.js sequent_template_renderer_bg.wasm; do
        [ -f "pkg/$file" ] || { echo "pkg/$file is missing; run $0" >&2; exit 1; }
    done
    if [ "$want" != "$have" ]; then
        echo "pkg/ was built from other sources (have ${have:-none}, want $want); run $0 and commit pkg/" >&2
        exit 1
    fi
    echo "pkg/ matches its sources ($want)."
    exit 0
fi

target="${CARGO_TARGET_DIR:-$HERE/target}"
# No build machine's paths in a committed binary.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$HERE=/template-renderer"
cargo build --locked --release --target wasm32-unknown-unknown
rm -rf pkg
wasm-bindgen --target web --out-dir pkg \
    "$target/wasm32-unknown-unknown/release/sequent_template_renderer.wasm"
rm -f pkg/.gitignore pkg/package.json
digest > pkg/SOURCE_SHA256
ls -l pkg
