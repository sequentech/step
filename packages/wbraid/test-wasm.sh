#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# Headless-browser tests: the wasm IndexedDB persistence backend (M3-B), and
# braid's peer-message regression tests marked `wasm_bindgen_test` (--lib).
# The browser build aborts on panic, so those cases must return errors there.
# Bash twin of test-wasm.ps1.
#
# Runs the `wasm-core` build (no `wasm-bindgen-rayon`, hence no atomics / shared
# memory), so it works in a plain headless browser with no SharedArrayBuffer /
# COOP-COEP setup. The production browser build is unaffected: `build-wasm.sh`
# still uses `--features wasm`, which adds the `wasm-bindgen-rayon` thread pool.
#
# IMPORTANT: runs from the repo root (this directory), NOT crates/braid, so the
# atomics `.cargo/config.toml` in crates/braid is not applied.
#
# Prerequisites: `wasm-bindgen-test-runner` (ships with wasm-bindgen-cli) and a
# WebDriver on PATH: `chromedriver` matching your Chrome, or `geckodriver` with
# Firefox (what the devcontainer ships). The runner takes whichever it finds.

set -euo pipefail

GREEN=$'\e[32m'
RED=$'\e[31m'
RESET=$'\e[0m'

cd "$(dirname "$0")"

# The test runner must match the wasm-bindgen crate version exactly (the
# devcontainer's devenv.nix pins the CLI to it).
WANT=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p}' Cargo.lock)
HAVE=$(wasm-bindgen-test-runner --version 2>/dev/null | awk '{print $2}' || true)
if [ "$HAVE" != "$WANT" ]; then
    echo "${RED}wasm-bindgen-test-runner ${HAVE:-not found} on PATH, but this workspace pins wasm-bindgen ${WANT}.${RESET}"
    echo "Install the matching CLI and put it first on PATH, e.g.:"
    echo "  cargo install wasm-bindgen-cli --version ${WANT} --locked --root ~/.wbraid-tools"
    echo "  export PATH=~/.wbraid-tools/bin:\$PATH"
    exit 1
fi
if ! command -v chromedriver >/dev/null 2>&1 && ! command -v geckodriver >/dev/null 2>&1; then
    echo "${RED}no WebDriver on PATH: need chromedriver (matching your Chrome) or geckodriver (Firefox).${RESET}"
    exit 1
fi

echo "${GREEN}Running wasm tests in a headless browser...${RESET}"

export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER="wasm-bindgen-test-runner"
# Set NO_HEADLESS=1 in your shell to watch the browser.

# --release, as build-wasm ships: in a debug build, compute_public_key's frame (the
# threshold dispatch expands every (T, P) arm) overflows wasm's 1 MiB stack, which
# has no guard page and traps as "index out of bounds".
if cargo test -p braid --release \
    --no-default-features --features wasm-core \
    --target wasm32-unknown-unknown \
    --lib --test wasm_indexeddb; then
    echo "${GREEN}wasm tests passed.${RESET}"
else
    code=$?
    echo "${RED}wasm tests failed (exit $code).${RESET}"
    exit $code
fi
