#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Build the portal embeds the Election Test Explorer frames in its reports:
#
#   OUTPUT_DIR/voter/embed.html   the voting portal's screens for a test's ballot
#                                 (packages/voting-portal/src/embed, protocol
#                                 sequent.voter-preview v2)
#   OUTPUT_DIR/admin/embed.html   the admin portal's screens for a test's event or tally
#                                 (packages/admin-portal/src/embed, sequent.admin-preview v1)
#
# Each is one self-contained HTML file (one classic inline script, styles, fonts and
# WebAssembly inlined), so a report unzipped and opened from file:// can frame it. They
# are built with the repository's own frontend toolchain: Node 20 or later and Yarn 1 over
# the packages/ workspaces, installed with the lockfile when packages/node_modules is absent
# (CI installs it as tests.yml does). The two builds run one after the other, each with at
# most NODE_OPTIONS' heap (default 4 GiB).
#
# Usage: scripts/e2e/build-explorer-embeds.sh OUTPUT_DIR
set -euo pipefail

if [ $# -ne 1 ]; then
    echo "usage: $0 OUTPUT_DIR" >&2
    exit 2
fi
ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
PACKAGES=$ROOT/packages
mkdir -p -- "$1"
OUTPUT=$(cd -- "$1" && pwd)

# Vite needs Node 20.19 or later: compare the major and minor versions.
node_version=$(node -p 'const [a, b] = process.versions.node.split("."); a * 1000 + Number(b)' 2>/dev/null || echo 0)
if [ "$node_version" -lt 20019 ]; then
    echo "build-explorer-embeds: Vite needs Node 20.19 or later (CI uses 20); found $(node --version 2>/dev/null || echo none)" >&2
    exit 1
fi
command -v yarn >/dev/null || {
    echo "build-explorer-embeds: yarn 1 is required (npm install --global yarn@1.22.22)" >&2
    exit 1
}

if [ ! -d "$PACKAGES/node_modules" ]; then
    echo "build-explorer-embeds: installing the frontend workspaces"
    PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 yarn --cwd "$PACKAGES" install --frozen-lockfile --non-interactive
fi

export NODE_OPTIONS=${NODE_OPTIONS:---max-old-space-size=4096}

started=$SECONDS
yarn --cwd "$PACKAGES/voting-portal" build:embed
yarn --cwd "$PACKAGES/admin-portal" build:embed

install -d "$OUTPUT/voter" "$OUTPUT/admin"
install -m 0644 "$PACKAGES/voting-portal/dist/embed/embed.html" "$OUTPUT/voter/embed.html"
install -m 0644 "$PACKAGES/admin-portal/dist/embed/embed.html" "$OUTPUT/admin/embed.html"

for embed in voter admin; do
    file=$OUTPUT/$embed/embed.html
    # The report must work from file://: no module script and no file beside the page.
    if grep -q '<script[^>]*type="module"' "$file" || grep -Eq '<script[^>]+src=|<link[^>]+stylesheet' "$file"; then
        echo "build-explorer-embeds: $file loads another file" >&2
        exit 1
    fi
    echo "$embed: $file ($(du -h "$file" | cut -f1))"
done
echo "build-explorer-embeds: built in $((SECONDS - started)) s"
