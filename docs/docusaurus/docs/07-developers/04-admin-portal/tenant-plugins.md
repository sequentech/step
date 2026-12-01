---
id: tenant_plugins
title: Tenant Plugins
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

Tenant plugins add a tenant-level screen to the Admin Portal with its own
records, permissions and history. Projects, a timeline planner, is the first.
Plugins are first-party code compiled into the release: a tenant can turn a
bundled plugin on or off, but cannot install code.

This is separate from the [Windmill plugin manager](../10-tutorials/04-plugins-manager-guide.md),
which loads WASM hooks for election processing.

## Architecture

```text
Admin Portal                         Harvest                         PostgreSQL
PluginRoute ── PluginHost ──▶ Hasura action ──▶ /plugins/execute ──▶ plugin_record
 (lazy bundle)  execute(op, data)               │                     plugin_record_event
                                                ├ verified JWT → Identity (tenant, actor, roles)
                                                ├ Registry: manifest, permission, lifecycle
                                                └ Plugin::execute(op, input, &dyn HostPorts)
```

The plugin is the hexagon's core; everything it touches is a port:

| Crate | Role |
|---|---|
| `packages/plugins/api` (`sequent-plugin-api`) | The versioned contract: `Manifest`, `Plugin`, the `RecordStore`, `Audit` and `Clock` ports, `PluginError`, `HistoryScope`. |
| `packages/plugins/host` (`sequent-plugin-host`) | `Registry`, authorization, lifecycle and the PostgreSQL adapter (`ScopedStore`). |
| `packages/plugins/projects` | The Projects plugin: domain, CSV import and export, operations. |
| `packages/harvest/src/routes/plugin_platform.rs` | The HTTP gateway and the Keycloak role provisioner. |

A plugin never receives a database connection, a tenant selector or a user.
The host binds every statement to the tenant and actor of the verified token
and to the plugin's own namespace, and rejects record kinds the manifest does
not declare.

### Versioning

`API_MAJOR` is the contract's major version. The registry refuses at startup a
plugin built for another major, and Harvest does not launch. Each manifest also
has a `data_version` for its stored records. A tenant whose stored version
differs from the bundled plugin's shows the plugin as incompatible: it cannot
be turned on and its operations are refused until a release migrates the data.

### Lifecycle

| State | Menu and route | Operations | Data, history, roles |
|---|---|---|---|
| Not set up / turned off | Hidden; the route explains how to turn it on | Refused (`plugin-disabled`) | Kept |
| Turned on | Shown to users with the read permission | Allowed per permission | Kept |

Turning a plugin on needs `tenant-write`. It creates the manifest's
permissions in the tenant realm and adds them to the `admin` group before the
state is committed; if Keycloak fails, the plugin stays off and a retry
completes the missing roles. Turning it off never removes roles or data. The
lifecycle row is locked, so turning a plugin off waits for operations in
progress, and concurrent changes are refused with `plugin-state-conflict`.

### Storage

Three tables, not tracked by Hasura, so the gateway is the only API:

- `plugin_tenant`: per tenant and plugin, its state, `data_version` and lifecycle `version`.
- `plugin_record`: JSON records with `kind`, optional `parent_id` and an optimistic `version`.
- `plugin_record_event`: append-only history of every change, with the actor,
  before and after values, and the record's parent at the time, so a parent's
  history keeps changes to children that were later deleted.

The actor is stored twice: the stable user ID (`updated_by`, `actor`) and the
username at the time (`updated_by_name`, `actor_name`), which is what screens
show.

Deleting a tenant deletes its plugin rows; otherwise history cannot be changed
or deleted.

Every change to `plugin_tenant` and `plugin_record` is also logged in the
tenant's admin audit log, like other admin changes: the gateway names the admin
with `audit::act_for`, and the `audit_change` trigger records the old and new
values.

Every operation runs in one transaction; any error rolls back all of its
writes and history. Updates and deletes name the version they replace; a
stale version is refused with `plugin-conflict` and the current record, so the
screen can offer it explicitly.

### Limits

Requests and CSV files are at most 1 MiB, records 64 KiB, pages 1000 rows.
Projects allows 1000 tasks per project, 200-character names and titles,
16,000-character notes and dates from 1900 to 2200.

### Projects: the configuration package schedule

A project can plan a configuration package's schedule. The schedule, the
configuration's revision and the manifest's digest come from the package's
own verified bytes, never from a request:

| Hasura action | Harvest route | Needs |
|---|---|---|
| `preview_project_schedule_import(document_id, name, timezone)` | `POST /plugins/projects/schedule-import/preview` | `admin-user`, `projects-manage` |
| `import_project_schedule(document_id, name, timezone)` | `POST /plugins/projects/schedule-import` | `admin-user`, `projects-manage` |

`document_id` is a configuration package the tenant uploaded (a signed ZIP).
In one transaction the route:

1. reads the package;
2. verifies it against the tenant's signing trust, as an import would
   (`configuration_package_schedule::package_schedule` in Windmill), without
   importing or recording anything;
3. reads the `export_scheduled_events` member and election names from its
   event archive;
4. runs the plugin's host-only operation with `source` = the configuration's
   external id, revision and manifest SHA-256.

The package must also fit the tenant's import chain for its configuration:
the package imported last, or one an import would accept after it. An older
or off-chain revision is refused, so a plan never starts from a superseded
schedule. An unsigned or encrypted delivery, a package the tenant's policy
refuses, or an event archive without exactly one scheduled-events CSV is
refused with `plugin-invalid-input`. A preview is rolled back.

`preview-schedule-import` and `import-schedule` are the plugin's
`host_operations`. The manifest declares them, but `POST /plugins/execute`
can't name them (`plugin-not-found`). Only host code calls them, through
`Registry::execute_host`, with the same tenant scope, permission, lifecycle,
1 MiB limit and transaction as client operations. The name and timezone are
the only request values a plan takes; the timezone is needed only when the
scheduled events don't share one. Election names only change task titles.

In the Admin Portal, **Projects → From configuration package** is shown to
users with `projects-manage` and `document-upload`. It uploads the signed ZIP as a private document
(`document-upload`), previews what the import would change (new, updated,
unchanged and removed tasks, and the tasks people added, which are kept), and
imports only the previewed values. A `.ezip` is refused before upload. The
screen calls the two actions above through `PluginHost.uploadDocument` and
`PluginHost.packageSchedule`, never `execute`.

| Scheduled events | Planning task |
|---|---|
| `START_`/`END_` of `LOCKDOWN_PERIOD`, `ENROLLMENT_PERIOD`, `READINESS_TEST`, `FINAL_TESTING`, `TEST_VOTING`, `VOTING_PERIOD`, per election | One task from the start to the end; a start or end alone is a milestone |
| `ALLOW_INIT_REPORT`, `ALLOW_VOTING_PERIOD_END`, `ALLOW_TALLY`, per election | A milestone |
| `CREATE_REPORT`, `SEND_TEMPLATE` | A milestone per scheduled event |
| Stopped or archived | Left out, and listed in the preview |
| Unknown processor, cron expression, missing offset, duplicate, end not after start | An error with the row's line; nothing is imported |

The mapping is one way. Tasks are plugin records: they carry no event
processor, payload or task id, and nothing in the plugin can create, change or
run a scheduled event.

Imports can be repeated. The project's id derives from the source key and each
task's from its schedule key (such as `voting-period/<election id>`), so a
reimport finds them again. It changes only the title, type and dates of the
tasks it created, creates tasks for new scheduled events, and deletes tasks
whose scheduled events are gone, all of them when the schedule is now empty
(a first import of an empty schedule is refused). Status, notes and order, the project's name
and timezone, and tasks people added are kept. Importing the same package
again changes no record. An older revision, or the same revision with other
bytes, is refused. An edit keeps a task's link to the schedule, and no client
can set or change it.

## Gateway

Hasura exposes three actions to the `admin-user` role, all forwarded to
Harvest with the caller's token:

| Action | Harvest route | Needs |
|---|---|---|
| `tenant_plugins` | `GET /plugins` | `admin-user` |
| `set_tenant_plugin_state(plugin_id, state, expected_version)` | `POST /plugins/state` | `admin-user`, `tenant-write` |
| `execute_plugin_operation(plugin_id, operation, data)` | `POST /plugins/execute` | `admin-user` and the operation's permission |

The gateway checks the operation's permission, or `tenant-write` for a state
change, before it contacts any backend. The token must be a tenant realm token (not an election event realm's) whose
subject is the Hasura user. Requests with unknown fields, such as a
`tenant_id`, are refused. Errors carry a stable `extensions.code`:
`plugin-forbidden`, `plugin-disabled`, `plugin-incompatible`,
`plugin-not-found`, `plugin-conflict` (with `extensions.current`),
`plugin-state-conflict`, `plugin-invalid-input` and `plugin-unavailable`.
Storage details are logged, never returned.

## Admin Portal

`src/plugins/` holds the frontend host:

- `registry.ts` lists the bundled contributions; each screen is a lazy chunk,
  never a URL from the server.
- `PluginProvider` loads the tenant's plugins and runs operations, discarding
  responses that arrive after the tenant changed.
- `PluginRoutes` adds menu items after Templates and renders `/plugins/:id`,
  explaining a plugin that is missing, off, incompatible or forbidden.
- `PluginSettings` is the Settings → Plugins tab.
- `NavigationGuard` holds menu navigation, browser Back and Forward, and tab
  closing while a screen has unsaved changes. It needs the portal's data
  router (`createBrowserRouter` in `src/index.tsx`).

A plugin screen receives a `PluginHost` with `execute(operation, data)` and
`can(permission)`; it never sees the tenant.

## Adding a plugin

1. Create a crate under `packages/plugins/<id>` that implements `Plugin` with a
   static `Manifest`: a lowercase `id`, `api_major: API_MAJOR`, its permissions,
   record kinds and one permission per operation. Keep the domain free of
   transport and storage types; use only the ports.
2. Test the domain directly, and the operations against the host with a
   disposable database (see below).
3. Add it to `registry()` in `plugin_platform.rs` and its permissions to
   `Permissions` in `sequent-core`, `IPermissions` in the Admin Portal and the
   default tenant realm.
4. Add a contribution to `src/plugins/registry.ts` with a lazily imported
   screen, and its translations in every language.

## Testing

```sh
# Domain and policy tests
cargo test -p sequent-plugin-api -p sequent-plugin-host -p sequent-plugin-projects

# PostgreSQL contract: each test creates and drops its own database
PLUGIN_TEST_DATABASE_URL=postgres://postgres:<password>@<host>:5432/postgres \
  cargo test -p sequent-plugin-host --test postgres -- --ignored

# Gateway
cargo test -p harvest --bin harvest plugin_platform

# Admin Portal
yarn --cwd packages/admin-portal jest src/plugins
yarn --cwd packages/admin-portal test:story src/plugins/projects/Projects.stories.tsx
```

Point `PLUGIN_TEST_DATABASE_URL` at a disposable server only: the tests create
databases named `plugin_test_*` on it.
