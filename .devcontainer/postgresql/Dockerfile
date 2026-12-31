# SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# Pinned by digest: the tag moves with every upstream rebuild.
FROM postgres:18-bookworm@sha256:d010eedf02d9fddccef1645e12d6ea4154b2b412606e130bc2149740613fcbc0

RUN apt-get update \
    && apt-cache showpkg postgresql-$PG_MAJOR-pgaudit \
    && apt-get install -y --no-install-recommends \
    postgresql-$PG_MAJOR-pgaudit postgresql-contrib postgresql-$PG_MAJOR-wal2json \
    && rm -rf /var/lib/apt/lists/* /var/log/apt /var/log/dpkg.log /var/log/alternatives.log

RUN mkdir -p /docker-entrypoint-initdb.d /etc/postgresql
COPY init.sh /docker-entrypoint-initdb.d/
COPY postgresql.conf /etc/postgresql/postgresql.conf
