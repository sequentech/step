#!/bin/sh
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# Gets the source of the server at the commit that these modules are written for, into the folder `ironkeep`.
set -eu
cd "$(dirname "$0")"
rev=$(cat ironkeep.rev)
[ -d ironkeep ] || git clone --quiet --filter=blob:none "${IRONKEEP_REPO:-https://github.com/edulix/ironkeep}" ironkeep
git -C ironkeep fetch --quiet origin "$rev"
git -C ironkeep checkout --quiet --detach "$rev"
