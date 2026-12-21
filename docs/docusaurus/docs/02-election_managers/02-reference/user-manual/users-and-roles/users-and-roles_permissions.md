---
id: users-and-roles_permissions
title: Permissions
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

Permissions are assigned to roles under **Users and Roles** > **Roles**. A user receives the
permissions of the roles assigned to them. Use the narrowest role that covers the user's work;
having access to an election event does not automatically grant access to every action or field in
it.

## Trustee and Admin Lockdown Roles

The `trustee` and `admin-lockdown` roles of a new tenant do not include the `admin-user`
permission. Trustees work with the key and tally ceremony permissions, and admin lockdown users
with the publication permissions and `document-read` and `document-download`, which let them
download exports. The admin portal runs their requests with those permissions.

Downloading or rendering a Post's report (its election returns, the report of a Post and country,
or a signed report) also needs that Post's permission label, as seeing its results does. A tally's archives (the results and PDF archives, and the tally's SQLite and XLSX
files) hold every Post of the tally, so they need the label of each of those Posts. A PDF rendered
from a Post's report keeps that Post, so downloading it needs the same label, and a report is
rendered only with the settings of the tally that produced it. A user without
labels gets the reports and archives of Posts without a label, and the documents of the whole event
that no tally or Post lists. A Post's document that has been moved to another election event, or out
of its event, is refused to everyone, as is a report that two tallies list.

Which Posts a tally's files belong to, and which tally a report is rendered with, is recorded by the
server when the tally runs. Editing a tally session or its executions (their elections, results or
files) changes neither. Tallies run before this release, and imported tallies, have no such record:
their reports and archives keep the Posts of their results, and their reports are rendered with the
default PDF settings even when a tally session is chosen. A file of such a tally that no results
give a Post (its SQLite or XLSX, or an archive of a tally whose results list no Post) is downloaded
or rendered only by users whose labels reach every election of the event; a user with only some of
those labels, or none, is refused. To get files with their Posts, recount the tally: a tally run
that creates new results records them, and the files it and its post-tally store, with the Posts it
counted. Post-tally of a tally without that record is refused. Exports and other documents of the
event that no tally lists are not affected.

Tenants created before this change keep the roles they were created with. After upgrading, open
**Users and Roles** > **Roles**, edit the `trustee` and `admin-lockdown` roles of each tenant, and
remove the `admin-user` permission from them. Add `document-read` and `document-download` to
`admin-lockdown`. Users must log in again for the change to apply.

## Secret Voter Field Permissions

Secret voter fields have independent read and write permissions so an operator can manage a value
without necessarily being able to see it.

| Permission | Allows |
|---|---|
| `voter-secret-attribute-read` | Explicitly reveal a secret value, include decrypted secret fields in a voter export, use declared secret variables in voter-level communications or reports, and download restricted decrypted voter exports. |
| `voter-secret-attribute-write` | Set, replace, clear, or import a secret voter value. It does not allow revealing an existing value. |

These permissions supplement the ordinary permission for the operation:

| Operation | Required permissions |
|---|---|
| Reveal a value | Voter read access and `voter-secret-attribute-read` |
| Create or edit a secret value | The corresponding voter create/write access and `voter-secret-attribute-write` |
| Import a CSV containing a secret column | Voter import/create access and `voter-secret-attribute-write` |
| Export decrypted secret columns | Normal voter export access and `voter-secret-attribute-read` |
| Send or generate an output that declares secret fields | The normal communication/report permission and `voter-secret-attribute-read` |

A standard voter list or export never needs either secret permission because secret columns are
omitted. A decrypted voter-export document remains restricted: downloading it checks
`voter-secret-attribute-read` again.

Assign read and write independently where duties require it. For example, an import operator can
receive secret-write without secret-read, while a support operator who must inspect a value can
receive secret-read without permission to change it.

## User Creation and Import Permissions

Creating a tenant user or importing a file of tenant users needs `user-create`; creating a voter or
importing a file of voters into an election event needs `voter-create`. Some fields determine what a
user can access, so setting them needs the same permissions as changing them on an existing user:

| Operation | Required permissions |
|---|---|
| Assign roles while creating a user | The create permission, `user-write` and `role-write` |
| Import a CSV whose `group_name` column names a group other than `voter` | The create permission, `user-write` and `role-write` |
| Import a CSV with a non-empty `permission_labels` value | The create permission and `permission-label-write` |
| Set the `trustee` attribute while creating a user | The create permission and `trustee-write` |
| Import a CSV with a non-empty `trustee` value | The create permission and `trustee-write` |
| Apply a configuration package that gives a new administrator a `trustee` | The permissions the package already needs and `trustee-write` |

The `trustee` attribute names the trustee a user acts as in the key and tally ceremonies. Changing it
on an existing user also needs `trustee-write`; an edit that sends back the user's current value
needs only the usual edit permission.

If a row needs a permission the importing user lacks, the whole import is rejected and the error
names the row and the column. Empty `group_name`, `permission_labels` and `trustee` cells need no
extra permission. The voters file inside an election event import follows the same rules, according to the
permissions of the user who imports the event.

Users always belong to the tenant they are created or imported into. Creating a user with a
`tenant-id` attribute is rejected. A `tenant-id` column in an import CSV is not used: it must be
empty or hold the id of that tenant, and the import is rejected for any other value.

## Monitoring Dashboard Permissions

Once an election event is set up for monitoring, its **Dashboard** tab shows the event's monitoring
dashboards, and each election's **Dashboard** tab shows them for that election's Post. Three
permissions govern them:

| Permission | Allows |
|---|---|
| `monitoring-view` | See the monitoring dashboards, view a widget's data and export it. |
| `monitoring-configure` | Edit widgets, dashboards and themes, and reset the event to a preset. |
| `monitoring-helpdesk-write` | Record helpdesk issues and change their status, from **Helpdesk issues** in the dashboard header. The Helpdesk figures count these issues until a helpdesk system is connected. |

The tab itself still needs `admin-dashboard-view` on the event, or `election-dashboard-tab` on an
election. With the tab but without `monitoring-view`, a user sees the standard dashboard. Permission
labels still apply: a user whose roles carry labels sees only the elections those labels allow, and
cannot choose any other.

Configuring changes the event, so it also needs `election-event-write`, and it is not possible once
the event is locked down.

New tenant realms come with all three permissions: the default tenant realm template and the
COMELEC template grant all three to the `admin` group and only `monitoring-view` to `admin-light`. A
deployment that stores the tenant template in S3 (`KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY`) must upload
the updated template before new tenants get them. Existing tenant realms get
`monitoring-helpdesk-write`, and their `admin` group gets it too, when Windmill's scheduler (beat)
starts after an upgrade; `step-cli step migrate-realm-permissions` does the same by hand.
`monitoring-view` and `monitoring-configure` are not added to existing realms; grant them to the
intended roles by hand. Users must log in again for a change to apply.

See [Monitoring](../../02-election-event/02-election_management_election-event_monitoring.md) for what
each permission shows and allows.

## Approval Matrix Permission

The **Approvals** tab of an election event shows its enrollment approval matrix to everyone who can
see the tab (`application-read`), who can also try enrollments in its test panel.

| Permission | Allows |
|---|---|
| `approval-matrix-write` | Save a new version of the election event's approval matrix. |

New tenant realms grant it to the `admin` group, in the default tenant realm template and in the
COMELEC template. Existing realms are not changed; grant it to the intended roles by hand.

See [Approvals](../../02-election-event/14-election_management_election-event_approvals.md) for the
matrix and its rules.

## Signature Permissions

The **Signatures** tab of an election event decides which protected actions need the signatures of
several people. Each part of it has its own permission, and signing each action has another.

| Permission | Allows |
|---|---|
| `election-event-signatures-tab` | Show the Signatures tab. It also needs at least one read permission below. |
| `signing-rules-read` | See the Protected actions sub-tab. |
| `signing-rules-write` | Edit the protected actions' rules. |
| `signing-certificates-read` | See the Certificates sub-tab. |
| `signing-issuers-write` | Import and remove trusted issuers. |
| `signing-checks-write` | Change the certificate checks. |
| `signing-certificates-register` | Register a certificate to a person. |
| `signing-certificates-revoke` | Revoke a registered certificate. |
| `signing-requests-read` | See the Requests sub-tab. Users limited by permission labels see their Posts' requests. |
| `signing-requests-cancel` | Cancel someone else's waiting request. The person who started a request can always cancel it. |
| `signing-requests-export` | Export the requests as CSV. |
| `sign-<action>` | Sign that action: `sign-initialize-voting`, `sign-open-voting`, `sign-close-voting`, `sign-generate-election-returns`, `sign-generate-reports`, `sign-generate-vvpat`, `sign-transmit-results`, `sign-approve-voter`, `sign-authorize-manual-verification`, `sign-approve-configuration`, `sign-key-ceremony` and `sign-tally-key`. |

Changing who can sign an action takes `role-write`, from the rule drawer or here. With `role-write`
but without `user-permission-write`, a user can turn only the `sign-<action>` permissions on or off; the
other permissions in the role's grid stay read-only for them. Changing any other permission still takes
both. Signers need no permission on the tab.

Turning a `sign-<action>` permission on or off for a role, creating a role that has one, and deleting a
role that holds one are written to the Logs of each election event that has a rule for that action. A
change that changes nothing (setting a permission the role already has) is not written. Some changes to
who can sign are not written to the Logs yet (a known gap):

- adding a user to a role, or removing them;
- granting a `sign-<action>` permission through a subgroup or a composite role. People who hold it that
  way can still sign, like those whose role holds it directly.

The platform's own permissions, these included, can't be deleted from **Users and Roles**.

New tenant realms get all of these permissions, held by the `admin` group. The janitor's client
template also has a sample preset: a **Configuration Manager** group (`configuration-manager`) with the
Protected actions, a **Security Officer** group (`security-officer`) with the Certificates, an **OFOV**
group (`ofov`) with the Requests, and an **Auditor** group (`auditor`) that reads all three. SBEIs can
sign the voting, results and voter approval actions, and trustees their key steps. The four groups also
get `election-event-read`, to reach an election event, and `election-read` and `area-read`, so that the tab
names Posts and countries; they don't get the general `admin-user` role. The Configuration Manager also gets
`role-read`, for the list of roles the rule editor picks signers from. So that the Security Officer can
change who signs, the preset also gives it `users-menu`, `role-read`,
`user-permission-read` and `role-write`, which open Users and Roles and change only the sign
permissions. It also gets `user-read`, because registering a certificate picks the person from the
tenant's users. The preset is a sample, still to be confirmed; adjust it to the organization's own
roles.

Existing tenant realms get the permissions, with their labels, when Windmill's scheduler (beat) starts
after an upgrade, retrying for about 15 minutes if Keycloak isn't reachable yet;
`step-cli step migrate-realm-permissions` does the same by hand. Only the permissions
are added: no role receives them. Assign them to roles in **Users and Roles** > **Roles**.

[Signature permissions](../../02-election-event/16-signatures/06-election_management_election-event_signatures_permissions.md)
lists each of these permissions with its label in Users and Roles, and the sample preset's
groups and rules; [Signatures](../../02-election-event/16-signatures/01-election_management_election-event_signatures.md)
describes the tab.

## Tenant Log Permissions

The tenant log records what happens outside election events; **Settings** > **Logs** shows it.

| Permission | Allows |
|---|---|
| `tenant-logs-read` | See the **Logs** tab in Settings and read the tenant log. Opening Settings also needs `settings-menu`. |
| `tenant-logs-export` | Export the tenant log from that tab as CSV, SQL or PDF. Also needs `tenant-logs-read`, to reach the tab. |

They are independent of `tenant-write`, which shows the other Settings tabs: a role with
`settings-menu` and `tenant-logs-read` but without `tenant-write` sees only **Logs**, and a role with
`tenant-write` but without `tenant-logs-read` sees every tab except **Logs**. The server refuses to
list or export the tenant log without them, whatever the user's other permissions.

`logs-read` and `logs-export` are the equivalent permissions for the **Logs** tab of an election
event. Exporting an election event's logs needs `logs-export`; earlier releases checked
`report-write`.

New tenant realms grant both tenant log permissions to the `admin` group, in the default tenant realm
template and in the janitor's client template. Existing tenant realms get both permissions, and their
`admin` group gets them too, when Windmill's scheduler (beat) starts after an upgrade;
`step-cli step migrate-realm-permissions` does the same by hand. Grant them to any other role in
**Users and Roles** > **Roles**. Users must log in again for the change to apply.

See [Settings > Logs](../settings/settings_logs.md) for the tab.

## Electoral Log Permissions

| Permission | Allows |
|---|---|
| `electoral-log-console-read` | Open the **Electoral Log** page and browse the records, ballots, voters and sequencer queue of the tenant's election events, or, in the super-admin tenant, of any tenant's. Usernames, IP addresses and countries show as `hidden`. |
| `electoral-log-personal-data-read` | See usernames, IP addresses and countries on the **Electoral Log** page. |
| `electoral-log-console-query` | Run read-only SQL queries on the **Electoral Log** page, in the super-admin tenant. A query reads the database of one election event, of any tenant, and also needs `electoral-log-personal-data-read`, because it reads personal data as it is stored. |

## Task Queue Permissions

These apply to users of the super-admin tenant only; in other tenants they grant nothing.

| Permission | Allows |
|---|---|
| `task-queues-read` | Open the **Task Queues** page: the environment's queues, their recent outcomes and throughput, and the messages in them, without their tasks' arguments. |
| `task-queues-write` | Replay or discard dead-lettered electoral-log events on the **Task Queues** page. Also needs `task-queues-read`. |
| `task-queues-query` | Run read-only SQL queries on the task-queue database from the **Task Queues** page. Queries read messages as they are stored, with their tasks' arguments, which can include voters' data. Also needs `task-queues-read`. |
