---
id: settings_configuration-package
title: Configuration Package
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

**Settings** > **Configuration package** imports a complete delivery exported by Election
Architect into the tenant: its configuration and settings, messaging accounts, roles,
administrator accounts, trustees and the election event with its census. The same page can
reset the tenant to what it was before its first package, so that the package and its roster
can be imported again.

## Importing a package

Importing needs the `tenant-write`, `user-write`, `role-write`, `trustee-create`,
`trustee-write` and `election-event-create` permissions on the tenant. Without them the page
says which grants are missing.

1. **Signer roster.** Where packages must be signed by Architect signers, the tenant needs an
   active signer roster first. Under **Architect signer roster**, select **Import signer
   roster**, choose the public roster file (`.json`) exported by Architect, and select **Verify
   roster**. If you received the roster's SHA-256 fingerprint through a separate trusted
   channel, enter it so the platform checks the file against it. Then select **Activate signer
   roster**. Activating asks you to sign in again if your last sign-in is not recent. Until a
   roster is active, signed package imports are blocked.
2. **Upload.** Select **Import package** and choose the signed ZIP, or the password-encrypted
   EZIP, exported by Architect. An encrypted package is unlocked in the browser with its
   password. Uploading changes nothing.
3. **Preview.** The platform compares the package with the tenant and shows, section by
   section, what would change and anything that blocks the import. A preview changes nothing.
   Under **The package must carry** you choose which sections are required; a required section
   that is missing blocks the preview.
4. **Review and apply.** Select **Review and apply**, check the sections that will change, and
   confirm. The sections are applied one at a time, in the order shown. Applying previews the
   package again first and stops at any blocker. If a section fails, the sections before it
   stay applied and the rest do not start; the page then offers to continue the same import
   once the cause is fixed.

The package's role permissions give each group it lists exactly the permissions it lists, with
two exceptions the receiving tenant manages itself: `tenant-reset` (see below), and
`sign-change-signing-rules` on the `admin` group. That permission is the signature that
Protected Actions settings changes need, and the tenant's upgrade gives it to `admin`. A
workbook written before it existed has no row for it, so a package can't tell whether it was
left out or revoked: importing one never removes it from `admin`, and never adds it to any
group. Any other group gets exactly what the package lists, so leaving it out of another
group's column removes it there.

A workbook without a `sign-change-signing-rules` row and a workbook with the row left blank
for `admin` make the same package: both mean "not granted to `admin`", and both leave an
existing grant on `admin` in place. A group listed with no permissions at all loses every
permission it has except `tenant-reset` and, on `admin`, `sign-change-signing-rules`. A group
the workbook doesn't list is not changed.

**History and receipts** lists earlier runs, and **On this tenant** shows the SHA-256 of the
package applied, who applied it and the task.

A signed package revision can be applied to a tenant only once. To import the same package
again, reset the tenant first.

## Resetting the tenant

The **Danger zone** card at the bottom of the page resets the tenant to what it was before its
first configuration package. It is meant for rehearsals and corrections: after a reset, the
package and its roster can be imported again from the start.

The card is shown only to administrators with the `tenant-reset` permission. The tenant's
administrator group has it by default. Importing a package never removes it from a group that
has it, so the administrator who imported a package can always reset it.

### What a reset deletes and keeps

The platform records the tenant's state when its first configuration package is uploaded (or,
at the latest, when it is first applied). A reset returns the tenant to that recorded state.

It deletes:

- the tenant's election events, with their elections, areas, candidates, voters, ballots,
  results, logs, files and voter sign-in realms;
- the settings, roles, administrator accounts, trustees and messaging accounts the package
  brought, returning the tenant's settings and its staff accounts, groups and roles to what
  they were before the first package;
- the package history, the staged uploads and the signer roster activated on this page, so
  they can be imported again.

It keeps:

- the tenant itself, with its name and slug;
- the tenant log, which gets an entry for the reset (the administration tenant's log gets one
  too, so the deployment's operators see every reset);
- the signing setup provisioned by the operator of the deployment;
- your own account and access.

A reset cannot be undone. Copies held in storage versioning or backups are not removed by it
and expire on their own schedule.

### A tenant with no recorded state

A tenant has no recorded state when its first package was imported before resets existed, or
when it already had an election event at its first upload. The card then says so, and a reset
returns the tenant to the state of a newly created tenant instead:

- its settings, branding and voting channels take the defaults of a new tenant;
- its sign-in groups and texts become those of the realm template new tenants are made with;
- the staff accounts created since its first package was applied are deleted. Accounts created
  before it stay, with the roles they have, except those that came from groups a new tenant
  doesn't have;
- of its stored records, only the key of the tenant log is kept, so the log goes on.

Its first package upload after the reset records its state, as for a new tenant.

### Running a reset

1. Select **Reset tenant…**. The dialog shows how many election events and stored records
   would be deleted, and any reason the reset can't run now. A reason about an election event
   names the event, and the elections in it where voting is open or ballots were cast, as the
   sidebar names them. The dialog checks again every 10 seconds while it is open.
2. Type `RESET` to confirm.
3. Select **Verify with Gold and reset**. A reset needs a Gold step-up made in the Admin Portal
   less than a minute ago, as publishing does: you confirm with your second factor (the code
   from your authenticator app, or your passkey). Back on this page, the reset starts if it is
   still allowed: if, say, voting opened meanwhile, the dialog shows why it can't run. Closing
   the dialog cancels it. An account without a second factor can't get Gold, so it can't
   reset. If you signed in with Gold within the last minute, the button reads **Reset tenant**
   and starts the reset straight away.
4. Keep the window open to follow the reset. When it finishes, the page says the package and
   its roster can be imported again.

While a reset is running, the tenant takes no changes: no ballots, no imports and no other
edits. If a reset fails, the dialog says why. A reset refused before it locked the tenant, for
example because your roles changed since the dialog opened, changes nothing and leaves the
tenant unlocked. A reset that fails later leaves the tenant locked, and the card says that a
reset did not finish. Select **Finish the reset…** to run it again; it picks up what the
earlier attempt left.

### Resetting the administration tenant

The administration tenant is the one that creates the other tenants. Its reset keeps them as
they are by default: nothing of theirs changes, and they keep working. The dialog lists them,
with their election events and stored records, so that you can also delete some of them with
the reset, with everything in them: their election events, voters, accounts, logs and files.

To delete a tenant, tick it and type its slug, as well as `RESET`. The reset
deletes exactly the tenants you ticked; a tenant created after you opened the dialog is kept.
Deleting tenants needs the tenant-delete permission, besides the reset permission: without
it, the dialog doesn't list them and the reset keeps them all. No tenant can be created while
the reset runs.

A tenant you tick must be deletable: the reasons a reset is refused (voting open, a task
running, ballots) apply to it. The dialog shows them under the tenant, and they stop the reset
only if you tick it. The administration tenant's log records the deletion of each tenant.

### When a reset is refused

The dialog lists every reason that applies:

| Reason | What to do |
|---|---|
| Resets are turned off in this deployment. | Ask the operator. |
| Tenant *slug*: a reason above. | A tenant you ticked to delete with the administration tenant's reset can't be deleted now, for that reason. Untick it to keep it, or remove the reason. |
| Tenant *slug*: the deployment's operator set it up. | The operator provisioned rows for that tenant (such as its signing requirement), which nothing deletes. Untick it to keep it, or ask the operator. |
| Nothing was imported into this tenant yet. | There is nothing to reset: no package, no election event and, for the administration tenant, no other tenant ticked to delete. |
| Wait for the running task to finish. | Another task of the tenant is running. Try again when it ends. |
| Voting is open in an election event. | Close voting first. |
| An election event is locked down. | A locked-down event can't be reset. |
| Ballots were cast or ballot boxes sealed. | The dialog lists the elections that hold them. By default, a tenant with ballots can't be reset. A deployment can allow it; the dialog then asks you to type `ERASE BALLOTS` to erase them too. The count includes the ballots kept from election events deleted earlier, whose electoral-log copies the reset also erases. |
| Its ballots can't be counted now. | A tenant you ticked to delete has election-event databases that can't be read now, so it isn't known what deleting it would erase. Typing `ERASE BALLOTS` doesn't lift it. Untick the tenant to keep it, or try again later. The same applies to a tenant an unfinished reset already deleted, whose ballots running the reset again erases. |
| You would lose a role, or a sign-in setting stops the reset. | The reset keeps your account and the roles your groups give you today. It refuses if restoring the recorded groups would take one of them away, or if the realm's sign-in settings would not let it restore the recorded accounts. The dialog names the groups, roles or emails, and the reset can't start while that applies. The reset checks again before it locks the tenant. |

### Deployment settings

Two environment variables control resets for the whole deployment. Set them the same way on
harvest and windmill:

| Variable | Default | Effect |
|---|---|---|
| `TENANT_RESET_ENABLED` | on | Set to `false` to turn resets off. While they are off, the pre-import state is not recorded either, so a tenant that gets its first package then resets to a new tenant's state later. |
| `TENANT_RESET_ALLOW_BALLOTS` | off | Set to `true` to let a reset erase cast or sealed ballots after the administrator types `ERASE BALLOTS`. |

The bulletin board (b4) keeps the bodies of large messages in S3, under `<board>/messages/`.
A reset deletes those of the tenant's boards when windmill is told where they are, with the
values b4 itself uses:

| Windmill variable | b4 variable | When unset |
|---|---|---|
| `WBRAID_B4_S3_BUCKET` | `S3_BUCKET_NAME` | The bodies are left in the bucket, and the reset's summary says so. |
| `WBRAID_B4_S3_ENDPOINT_URL` | `AWS_ENDPOINT_URL` | AWS's own S3 endpoint. |
| `WBRAID_B4_S3_ACCESS_KEY_ID`, `WBRAID_B4_S3_SECRET_ACCESS_KEY` | `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | Windmill's own AWS credentials, which must be allowed to list and delete those keys. |

Custom URLs (Cloudflare DNS records and page rules) are created by harvest and removed by
windmill, when an election event is deleted or a tenant is reset. Set `CLOUDFLARE_ZONE`,
`CLOUDFLARE_API_KEY` and `CUSTOM_URLS_IP_DNS_CONTENT` on windmill too, with harvest's values.
Without the first two, nothing is removed; without the address, the records of custom URLs
made before records were tagged are left.

An election event's files, realm, custom URLs and electoral-log database go once its deletion
is committed. If any of them can't be removed, the deletion task records what is left and runs
again every 10 minutes for an hour, doing only that. If it still fails, the task stays failed
with what is left in its annotations.
