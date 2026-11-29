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
reset the tenant to its starting point, saved when it was created, so that the package and its
roster can be imported again.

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

**History and receipts** lists earlier runs, and **On this tenant** shows the SHA-256 of the
package applied, who applied it and the task.

A signed package revision can be applied to a tenant only once. To import the same package
again, reset the tenant first.

## Resetting the tenant

The **Danger zone** card at the bottom of the page resets the tenant to its starting point:
what it was when it was created. Everything done since is undone, whether it came from a
configuration package or was made by hand. It is meant for rehearsals and corrections: after a
reset, the tenant can be set up again from the start.

The card is shown only to administrators with the `tenant-reset` permission. The tenant's
administrator group has it by default. Importing a package never removes it from a group that
has it, so the administrator who imported a package can always reset it.

### What a reset deletes and keeps

The platform records the tenant's starting point when the tenant is created. Tenants created
before resets existed get theirs when the platform's services next start, if they have no
election event and no configuration package yet; failing that, when their first package is
uploaded or applied. A reset returns the tenant to that recorded state.

It deletes:

- the tenant's election events, with their elections, areas, candidates, voters, ballots,
  results, logs, files and voter sign-in realms;
- the settings, roles, administrator accounts, trustees and messaging accounts added since,
  by a package or by hand, returning the tenant's settings and its staff accounts, groups and
  roles to what they were when it was created;
- the package history, the staged uploads and the signer roster activated on this page, so
  they can be imported again.

It keeps:

- the tenant itself, with its name and slug;
- the tenant log, which gets an entry for the reset;
- the signing setup provisioned by the operator of the deployment;
- your own account and access.

A reset cannot be undone. Copies held in storage versioning or backups are not removed by it
and expire on their own schedule.

### Running a reset

1. Select **Reset tenant…**. The dialog shows how many election events and stored records
   would be deleted, and any reason the reset can't run now.
2. If your last sign-in is more than 5 minutes old, select **Sign in again** and reopen the
   dialog.
3. Type the tenant's slug to confirm, and select **Reset tenant**.
4. Keep the window open to follow the reset. When it finishes, the page says the tenant can
   be set up again or a package imported.

While a reset is running, the tenant takes no changes: no ballots, no imports and no other
edits. If a reset fails, the tenant stays locked and the card says that a reset did not finish.
Select **Finish the reset…** to run it again; it picks up what the earlier attempt left.

### When a reset is refused

When a reset can't run, the dialog shows only the reasons, each one that applies:

| Reason | What to do |
|---|---|
| Resets are turned off in this deployment. | Ask the operator. |
| The administration tenant can't be reset while other tenants exist. | The tenant that holds the administrators of other tenants can only be reset when it is the only tenant. |
| This tenant has no saved starting point. | It imported a package or got an election event before resets existed, so what it started as is unknown. Such a tenant can't be reset. |
| This tenant's starting point isn't saved yet. | Nothing has changed since the tenant was created. The starting point is saved when the services next start. |
| Wait for the running task to finish. | Another task of the tenant is running. Try again when it ends. |
| Voting is open in an election event. | Close voting first. |
| An election event is locked down. | A locked-down event can't be reset. |
| Ballots were cast or sealed. | By default, a tenant with ballots can't be reset. A deployment can allow it; the dialog then asks you to type `ERASE BALLOTS` to erase them too. |
| You would lose a role, or a sign-in setting stops the reset. | The reset keeps your account and the roles your groups give you today. It refuses if restoring the recorded groups would take one of them away, or if the realm's sign-in settings would not let it restore the recorded accounts. |

### Deployment settings

Two environment variables control resets for the whole deployment. Set them the same way on
harvest and windmill:

| Variable | Default | Effect |
|---|---|---|
| `TENANT_RESET_ENABLED` | on | Set to `false` to turn resets off. While they are off, starting points are not recorded either, so a tenant created or changed then may not be resettable later. |
| `TENANT_RESET_ALLOW_BALLOTS` | off | Set to `true` to let a reset erase cast or sealed ballots after the administrator types `ERASE BALLOTS`. |
