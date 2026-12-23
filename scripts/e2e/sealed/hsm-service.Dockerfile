# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# SoftHSM and the tools the sealed trustee keys e2e needs around the
# hsm-service binary, which is mounted, not built here.
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends softhsm2 openssl ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
