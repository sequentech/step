#!/bin/sh
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# A database for Ironkeep beside those of the platform: the image runs this when it starts for the first time
set -eu
psql -v ON_ERROR_STOP=1 -U "${POSTGRES_USER:-postgres}" -d postgres <<'SQL'
create role ironkeep login password 'ironkeep';
create role harvest_keycloak login password 'harvest_keycloak';
alter role harvest_keycloak set search_path = keycloak, public;
create database ironkeep owner ironkeep;
SQL
psql -v ON_ERROR_STOP=1 -U "${POSTGRES_USER:-postgres}" -d ironkeep -c 'create extension if not exists pg_trgm; create extension if not exists unaccent; create schema keycloak authorization ironkeep'
