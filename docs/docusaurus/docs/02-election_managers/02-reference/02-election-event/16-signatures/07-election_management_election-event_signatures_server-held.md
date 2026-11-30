---
id: election_management_election_event_signatures_server_held
title: Signing with a server-held key
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

Some servers hold a signing key for each signer. On those servers, a signer signs a
protected action that has no document, such as **Start voting** or **Close voting**,
without a certificate file: the signer checks the request, signs in again with their
second factor, and the server signs with the key it holds for them.

Everything else keeps the certificate file, as described in
[Signing a protected action](./05-election_management_election-event_signatures_signing.md):

- actions that sign a document, such as election returns and reports (EML or PDF);
- every action on a server that doesn't hold signers' keys.

The Admin Portal asks the server which case applies when the **Signatures** tab or a
request opens, and shows the matching dialog.

## Signing

1. Open the request and select **Sign**. The dialog shows the action, the scope and the
   signing code, and a note that you will sign in again before the server signs.
2. Select **Sign**. You are taken to the sign-in page. Sign in with your second factor: the code
   from your authenticator app, or your passkey.
3. You return to the same request and the signature is made at once. **Signed** shows the
   time, "With your server-held signing key" and how many signatures are in. Select
   **Done**.

Each sign-in serves one signature, and it has to be recent: if you wait too long between
signing in and signing, the server asks you to sign in once more. When that happens the
dialog takes you back to the sign-in page by itself, once.

If someone cancelled the request or changed it while you were signing in, it isn't signed
on your return: check it again before you sign.

## In the Requests tab

A signature made with a server-held key carries no certificate. In the **Requests** tab,
the last signature of a request made that way shows "With the server-held key" under the
signer's name.

## Problems and what they mean

| Message | Meaning | What to do |
|---|---|---|
| The server needs a more recent sign-in with your second factor. Sign again to sign in once more. | The second sign-in was also too old when it reached the server. | Select **Sign** again and sign in. |
| This server doesn't sign with server-held keys. Close the request and open it again. | The server no longer signs with server-held keys. | Open the request again: it offers the certificate file. |
| The sign-in couldn't start. Try again. | The browser couldn't keep the signature during the sign-in, or the sign-in page didn't open. | Select **Sign** again. |
| You have already signed this request. | You already signed it. | Nothing: the next signer signs. |
