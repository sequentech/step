#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
#
# Fails when a built portal bundle contains more than one copy of MUI's
# FocusTrap. Two copies mean two ModalManagers whose focus traps can fight
# and overflow the stack (BUG-CODE-006, meta#15736).
#
# Usage: scripts/check-single-mui-focustrap.sh [dist-dir]
#   dist-dir defaults to packages/admin-portal/dist (run after its build).
set -euo pipefail

DIST="${1:-$(dirname "$0")/../packages/admin-portal/dist}"
# MUI FocusTrap's candidatesSelector; app code uses a different selector.
MARKER='[contenteditable]:not([contenteditable="false"])'

if [ ! -d "$DIST" ]; then
    echo "error: $DIST not found; build the portal first" >&2
    exit 2
fi

COUNT=$(find "$DIST" -name '*.js' -print0 | xargs -0 grep -oF -- "$MARKER" | wc -l)
echo "MUI FocusTrap copies in $DIST: $COUNT"
if [ "$COUNT" -gt 1 ]; then
    echo "error: more than one MUI FocusTrap bundled; check webpack externals and @mui/material resolutions" >&2
    exit 1
fi
