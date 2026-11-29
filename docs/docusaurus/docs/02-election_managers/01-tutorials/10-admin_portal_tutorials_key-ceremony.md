---
id: admin_portal_tutorials_key-ceremony
title: Key Ceremony
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

A key ceremony uses the native wbraid distributed key generation protocol to
create an election public key. Each trustee keeps its private identity and
protocol state on its own machine. The platform receives public keys, signed
protocol messages, and public custody proofs.

## Prepare trustees

Each trustee generates its identity with the native trustee tool:

```sh
trustee generate --trustee-config trustee.toml
trustee public-keys --trustee-config trustee.toml
```

Register both the signing public key and share encryption public key in
**Settings → Trustees**. Assign a trustee account whose `trustee` attribute
matches the registered trustee name. Complete that account's required profile
and MFA enrollment, configure the runner, and start it:

```sh
trustee start --trustee-config trustee.toml
```

See [Wbraid trustee configuration](../../07-developers/09-wbraid/trustee-configuration.md)
for runner authentication and service settings. Securely back up `trustee.toml`
and the runner's `message_store` directory. The protocol state contains the
trustee's election shares; preserving just its identity file is insufficient
for recovery.

## Start a manual ceremony

1. Sign in as an administrator and select the election event's **Keys** tab.
2. Choose **Create Key Ceremony**, select the trustees and election scope,
   and set a threshold between two and the number of selected trustees.
3. Leave **Automatic Ceremony** disabled and confirm creation.

The runners exchange and verify native DKG messages. **SHARES_POSTED** means
that a trustee has posted shares and is still generating its key. The custody
steps become available only after the joint public key is verified and all
trustees have generated their keys. A manual ceremony remains **IN_PROGRESS**
until every participating trustee confirms custody, even if its threshold is
lower than the number of trustees.

## Confirm local custody

Each participating trustee signs in to the administration portal, selects the
ceremony's key action, and completes these steps:

1. Choose **Download Custody File**. The downloaded `<trustee>-custody.json`
   contains public identifiers and the trustee's registered public keys.
2. Save two copies of this public file and confirm that you have saved them.
3. Upload the same file at **Confirm Trustee Custody**. A running server trustee
   creates the signed custody proof automatically. Wait for it to respond.
4. If the tenant requires an additional approval signature, complete the signing
   dialog. The proof alone does not complete that approval.

Keep the custody file for future manual tallies. No command or access to the
trustee machine is needed for these portal steps. If the trustee server has not
responded, check that it is running with the correct identity and upload the file
again. Failed proof requests can also be retried by uploading the file again.

The custody file contains no private key or recoverable protocol state. The
server operator must separately back up `trustee.toml` and the runner's private
protocol state as described above. Saving the public file does not prove that
these private backups exist.

Offline trustees can still create a proof locally and upload it in the same step:

```sh
trustee attest --request trustee1-custody.json --trustee-config trustee.toml --output signed-custody-proof.json
```

A proof is scoped to its tenant, election event, ceremony, and trustee. A proof
from another trustee or ceremony is rejected. Confirming custody changes that
trustee to **CUSTODY_CONFIRMED**. Once every trustee has confirmed custody and any
required approval signatures are complete, the ceremony becomes **SUCCESS**.
The administrator can then publish ballot styles and open voting.

A trustee whose custody is confirmed sees **Custody confirmed** and a message
that no further action is required from them. If other trustees are still pending,
the ceremony also explains that it is waiting for their custody confirmation and
any required approval. **More actions → Reconfirm custody (optional)** opens the
confirmation step again; using it is not required to complete the ceremony.
Until custody and any required approval are recorded, the wizard continues to
show **Custody confirmation required** and blocks advancing past that step.
Completed custody cannot be downgraded by downloading another request. Retain the public
file for future tally ceremonies. Upload that same file to authorize a manual
tally; the server creates a new proof bound to that tally session. Offline
trustees instead create a new proof with `--tally-session-id <tally UUID>`. A key
ceremony proof cannot be replayed as a tally proof.

If generation fails, the ceremony displays **FAILED** and its failure reason.
Resolve the runner or protocol failure before arranging a replacement ceremony.


Browser trustees can generate or import their identity and participate from the
portal's `/trustee` screen. Start the browser trustee and keep its page open.
In another tab, upload the saved custody file to the ceremony wizard;
the browser generates the proof automatically. For a manual proof file, stop the
runner and choose **Advanced → Generate signed custody proof manually** with the saved
public request, then upload the result to the ceremony wizard.
Keep private backups of both the keys and browser
sessions. See [browser trustee setup](../../07-developers/09-wbraid/trustee-configuration.md#browser-trustees)
for key registration, browser storage recovery, and tally restore instructions.

## Custody files opened by the HSM

A trustee server can leave its keys to the platform's HSM instead of keeping a
keys file (custody `HSM_SEALED`). Such a server registers its own
public keys when it starts, and a key ceremony that includes it must be manual.
See [the HSM custody setup](../../07-developers/09-wbraid/trustee-configuration.md#sealed-keys)
for the server's setup.

Once the trustee server has generated its keys for the ceremony, the HSM
encrypts them under that trustee's own data key, and the portal offers them as
the trustee's custody file. The trustee's members, the people whose accounts carry the trustee's
name in their `trustee` attribute, keep that file and upload it each time the
trustee takes part: to confirm custody, and to authorize each manual tally. The
file opens only through the platform's HSM, after a member signs in again with
their password and authenticator code. Each member needs an authenticator
registered on their account before their first upload, since that sign-in
doesn't set one up.

A member of the trustee signs in to the administration portal, selects the
ceremony's key action, and completes these steps:

1. Choose **Download Custody File**. The file is saved as
   `<trustee>-custody-<key ceremony ID>.json`. If the file is still being
   prepared, the portal says so and starts the download as soon as it is ready.
2. Save two copies in separate safe places. Check **First copy saved** and
   **Second copy saved**, then choose **Confirm Saved Copies and Continue**.
3. At **Confirm Trustee Custody**, upload one of the copies.
4. When the portal takes you to sign in again, enter your password, then the
   code from your authenticator. The portal keeps the file meanwhile: it brings
   you back to this step and continues the upload, so you don't choose the file
   again. If signing in takes more than ten minutes, upload the file again.
5. Wait while the trustee server opens the keys and creates the custody proof,
   then complete any required approval signature.

Keep both copies for as long as the election event may need a tally. The
portal stops offering the download once custody is confirmed or the ceremony
has moved on, and without the file the trustee cannot take part in a tally. The
second copy stands in for the first if it is lost or damaged.

Every upload of the custody file needs its own sign-in with password and
authenticator, so the portal asks for one each time, even if you signed in that
way a few minutes earlier. At each manual tally, upload one of the copies and
sign in again the same way. After a custody
check, the trustee server forgets the opened keys at once; for a tally, it holds
them in its memory only while the tally runs. If the trustee server does not
respond, check that it is running and upload the file again.

### If the portal refuses a file

- Sign-in required (`trustee-keys-step-up-required`): "Sign in again with your
  password and authenticator to open your custody file." The platform
  did not receive a recent sign-in with both. Choose **Sign in again** and
  complete both steps; the upload continues when you return.
- Wrong file (`trustee-keys-wrong-file`): "This is not your trustee's custody
  file for this key ceremony." The file was made for another trustee, election
  event or key ceremony. Upload the copy whose name has your trustee and this key
  ceremony's ID.
- Custody mismatch (`trustee-keys-custody-mismatch`): "This file does not match
  how your trustee keeps its keys." The custody file of a trustee that keeps its
  own keys was uploaded for a trustee whose keys the HSM keeps, or the other way
  round. Upload the custody file you downloaded in this trustee's key ceremony.
- File not ready yet (`sealed-keys-pending`): the HSM does not have the
  trustee's keys yet. At the download the portal says "Your custody file is
  being prepared" and tries again on its own for about two minutes. If it then
  says "Your custody file is not ready yet", try the download again in a few
  minutes. If that keeps happening, ask the trustee server's operator to check
  that it is running.

The trustee server can also fail to open the file after the upload:

- "Your sign-in no longer allows opening your custody file": the sign-in
  expired before the server opened the keys. Choose **Sign in again**.
- "The HSM refused to open this file for you": check that it is your own
  trustee's custody file for this key ceremony, and that you signed in with your own
  account.
- "This custody file is damaged or was not made for your trustee's keys": upload
  one of your saved copies, the other one if this copy is damaged.
- "Your trustee server does not hold the keys this step needs": ask the trustee
  server's operator to check it.
- "The HSM could not open your custody file right now": try again in a few
  minutes.

A trustee server that restarts before the HSM has its keys loses them. The
ceremony then fails with a reason that names `TRUSTEE_KEYS_LOST`, and a new key
ceremony is needed.

A custody file opened by the HSM works only in the election event and key
ceremony it was made for. An election event imported from an archive is a copy
with new IDs, so the HSM cannot open the original event's custody files there:
the portal refuses them as the wrong file, and offers no new ones. Before a
copied event can be tallied, run a new key ceremony in it.
