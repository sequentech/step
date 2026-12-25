---
id: ironkeep
title: Ironkeep in place of Keycloak
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

[Ironkeep](https://github.com/edulix/ironkeep) is an identity server in Rust that
speaks the protocols, the Admin API and the realm files of Keycloak.
`packages/ironkeep-extensions` has the platform's modules for it: the same
authenticators, required actions, form actions, mappers and endpoints as
`packages/keycloak-extensions`, with the same provider ids and settings.

Keycloak is the default in every environment. Ironkeep is opt-in, for trying it
out. Its repository is private today: you need a GitHub account that can read it.

## Moving parts

| Part | Where | What it does |
| --- | --- | --- |
| Modules | `packages/ironkeep-extensions/crates/*` | One crate for each area, such as `otp`, `enrollment` or `theme` |
| Program | `packages/ironkeep-extensions/server` | Ironkeep with all modules compiled in |
| Version of the server | `packages/ironkeep-extensions/ironkeep.rev` | The commit of Ironkeep that the modules are written for; `fetch-ironkeep.sh` checks it out |
| Image | `packages/Dockerfile.ironkeep` | Same user, ports, paths and `KC_*` variables as the Keycloak image |
| Devcontainer overlay | `.devcontainer/docker-compose-ironkeep.yml` | Runs the image as the service `keycloak` |
| CI | `.github/workflows/ironkeep-extensions.yml` | Format, clippy and tests. Skipped, with a warning, when the source of the server cannot be read |

The [README of the modules](https://github.com/sequentech/step/blob/main/packages/ironkeep-extensions/README.md)
says how to build and test them, where each Java provider went, which variables
and options they read, and what does not work.

## Run it in the devcontainer

The overlay replaces the container of the service `keycloak`. Its name, port
8090, environment and command line stay the same, so Hasura, Harvest, Windmill
and the portals need no change. Ironkeep creates its tables in a database of its
own, `ironkeep`, in the same `postgres-keycloak` container; Keycloak's database is
not touched. Realms in `.devcontainer/keycloak/import` are imported unless they
exist.

Run Compose from the checkout's host path:

```sh
packages/ironkeep-extensions/fetch-ironkeep.sh
cd "$LOCAL_WORKSPACE_FOLDER/.devcontainer"
docker compose -f docker-compose.yml -f docker-compose-ironkeep.yml up -d --build keycloak
docker compose logs -f keycloak
```

The first build takes some minutes. In the `ui-keycloak` mode, put its overlay
before this one:

```sh
docker compose -f docker-compose.yml -f docker-compose-ui-keycloak.yml \
    -f docker-compose-ironkeep.yml up -d --build keycloak
```

Go back to Keycloak, with everything that was in it:

```sh
docker compose up -d keycloak
```

To start again with an empty Ironkeep, stop it and drop its database:

```sh
docker compose stop keycloak
docker compose exec postgres-keycloak dropdb -U postgres ironkeep
```

`start-dev` encrypts the secrets in the database with a key that everybody knows.
Never use it with data of real people.

## What to expect

- Services that read Keycloak's tables directly (`KEYCLOAK_DB__*`) do not find the
  users of Ironkeep: lists and imports of voters, and reports that count them, do
  not work. Logins, tokens and the Admin API do not depend on those tables.
- Theme folders have no effect. The look and the texts are compiled in, from
  `packages/ironkeep-extensions/crates/theme`.
- `kcadm.sh` is not in the image. Use the Admin API or the console at
  `http://127.0.0.1:8090/admin`.
- The server names the options of Keycloak that mean nothing to it in one warning
  when it starts, such as `--features`.

## Change a module

Provider ids, setting names, notes and form fields are a contract with realm files
and with other services: keep them, and change the Java module as well as long as
both exist. A new provider in `packages/keycloak-extensions` needs a row in the
README's table; `server/tests/providers.rs` fails without one.

```sh
cd packages/ironkeep-extensions
export DATABASE_URL=postgres://ironkeep@localhost:5432/postgres
cargo nextest run -p sequent-otp      # the crate that you changed
cargo nextest run -p sequent-ironkeep # the tables of the README
```

A new version of the server means a new commit in `ironkeep.rev`: run
`fetch-ironkeep.sh`, then the tests of the whole workspace.
