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

### Running a reset

1. Select **Reset tenant…**. The dialog shows how many election events and stored records
   would be deleted, and any reason the reset can't run now.
2. Type the tenant's slug to confirm.
3. Select **Verify with Gold and reset**. A reset needs a Gold step-up made in the Admin Portal
   less than a minute ago, as publishing does: you confirm with your second factor (the code
   from your authenticator app, or your passkey). Back on this page, the reset starts if it is
   still allowed: if, say, voting opened meanwhile, the dialog shows why it can't run. Closing
   the dialog cancels it. An account without a second factor can't get Gold, so it can't reset. If you signed in with Gold within the last minute, the button
   reads **Reset tenant** and starts the reset straight away.
4. Keep the window open to follow the reset. When it finishes, the page says the package and
   its roster can be imported again.

While a reset is running, the tenant takes no changes: no ballots, no imports and no other
edits. If a reset fails, the tenant stays locked and the card says that a reset did not finish.
Select **Finish the reset…** to run it again; it picks up what the earlier attempt left.

### When a reset is refused

The dialog lists every reason that applies:

| Reason | What to do |
|---|---|
| Resets are turned off in this deployment. | Ask the operator. |
| The administration tenant can't be reset while other tenants exist. | The tenant that holds the administrators of other tenants can only be reset when it is the only tenant. |
| No pre-import state was recorded for this tenant. | The first package was imported before resets existed, or the tenant already had an election event when its first package was uploaded. Such a tenant can't be reset. |
| Nothing was imported into this tenant yet. | There is nothing to reset. |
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
| `TENANT_RESET_ENABLED` | on | Set to `false` to turn resets off. While they are off, the pre-import state is not recorded either, so a tenant that gets its first package then can't be reset later. |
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
windmill, when an election event is deleted or a tenant is reset. Set `CLOUDFLARE_ZONE` and
`CLOUDFLARE_API_KEY` on windmill too, with harvest's values; without them, nothing is removed.
