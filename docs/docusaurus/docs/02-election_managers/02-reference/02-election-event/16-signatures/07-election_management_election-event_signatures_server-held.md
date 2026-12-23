---
id: election_management_election_event_signatures_server_held
title: Signing with a server-held key
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

Some servers hold a signing key for each signer. On those servers, a signer signs a
protected action without a certificate file, such as **Start voting**, **Close voting**,
the election returns, the reports or the transmission of results: the signer checks the
request, signs in again with their second factor, and the server signs with the key it
holds for them.

For an action that signs a PDF, such as the election returns or a report, the key signs
the PDF's SHA-256, which the dialog shows. A PDF changed by a single byte no longer
matches that signature. The PDF is released exactly as it was signed, without a signature
inside it: who signed it, with which key and under which certificate, is in the request
and the signing log.

For the transmission of results, the key signs the request, which names the EML's
SHA-256, and the EML itself. The transmission package lists each signer with the public
key of their certificate and that EML signature, as it does for a certificate file, so the
receiving servers check it the same way. When the Post has a transmission configuration of
its members, only those members sign, and a member it pins a certificate to signs only
with that certificate: a server-held key whose certificate is another one can't sign.

The certificate file stays, as described in
[Signing a protected action](./05-election_management_election-event_signatures_signing.md):

- on a server that doesn't hold signers' keys;
- for a PDF that someone already signed with a certificate file: one PDF carries one kind
  of signature, so the next signers use their certificate file too.

A transmission is different: each signature of its EML is detached, so its members may mix
certificate files and server-held keys.

The Admin Portal asks the server which case applies when the **Signatures** tab or a
request opens, and shows the matching dialog.

## Signing

1. Open the request and select **Sign**. The dialog shows the action, the scope and the
   signing code, and a note that you will sign in again before the server signs. For a
   document it shows the document's name, type and SHA-256: select **Open the document**
   to read it (the browser checks it against that SHA-256 first), then tick **I have
   checked the** document.
2. Select **Sign**. You are taken to the sign-in page. Sign in with your second factor:
   the code from your authenticator app, or your passkey.
3. You return to the same request and the signature is made at once. **Signed** shows the
   time, "With your server-held signing key" and how many signatures are in. Select
   **Done**.

Each sign-in serves one signature, and it has to be recent: if you wait too long between
signing in and signing, the server asks you to sign in once more. When that happens the
dialog takes you back to the sign-in page by itself, once.

If someone cancelled the request or changed it while you were signing in, it isn't signed
on your return: check it again before you sign.

## Certificates of server-held keys

The server's certification authority issues each signer's key a certificate the first time
the key signs a document: the election returns, a report or the transmission of results.
It does so with the sign-in the signer made to sign. The certificate names the signer by
their name and their user id, and is valid for at most five years. Every document the key
signs afterwards carries the same certificate. A signature for an action without a
document carries none.

The certification authority certifies only the members who act for one of the tenant's
trustees. A key's status is its certificate's: once the key is disabled, its certificate is
no longer valid.

## Disabled keys

An administrator with the permission to revoke certificates can disable a signer's
server-held key, giving a reason. A disabled key signs nothing more, and the requests
still waiting that it signed are cancelled with the reason "A certificate or key that
signed it was revoked": start them again so that other signers sign. The change is in
the audit log under the administrator's name.

## Who can sign a request

A request waits only for the people who can sign it, and the server decides who they are
with the same rule it applies when someone signs. Besides the action's sign permission,
the request's Post and the request's own signing rule, a server-held key adds two
conditions:

- the key isn't disabled;
- for a document (the election returns, a report or the transmission of results), the key
  already has its certificate, or the signer's account is linked to one of the tenant's
  trustees, so that the certification authority can issue it one.

Someone who doesn't meet them, such as an administrator who carries a Post's label but
isn't linked to a trustee:

- doesn't get the request in **Waiting for my signature**, in its count or in
  **Waiting for this Post**;
- isn't listed among its signers who haven't signed;
- can still open it if they started it or can read the requests, but only to view it:
  instead of **Sign**, one line says why they can't sign it.

The number of signatures a request needs never goes down: it is the one its rule fixed when
the request started. Leaving someone out only changes who counts towards it. When fewer
people who can sign remain than the signatures it still needs, the request says it can't
be completed: link the missing signers to a trustee, or cancel the request and start it
again once enough people can sign it.

## In the Requests tab

In the **Requests** tab, the last signature of a request made with a server-held key shows
"With the server-held key" under the signer's name. In the request, a signer whose key
signed a document shows the name on their key's certificate.

## Problems and what they mean

| Message | Meaning | What to do |
|---|---|---|
| The server needs a more recent sign-in with your second factor. Sign again to sign in once more. | The second sign-in was also too old when it reached the server. | Select **Sign** again and sign in. |
| This server doesn't sign with server-held keys. Close the request and open it again. | The server no longer signs with server-held keys. | Open the request again: it offers the certificate file. |
| The sign-in couldn't start. Try again. | The browser couldn't keep the signature during the sign-in, or the sign-in page didn't open. | Select **Sign** again. |
| Your server-held signing key is disabled: you can't sign with it. | An administrator disabled your key. | Ask an administrator; other signers sign the request. |
| The Post's transmission configuration doesn't let you sign this transmission with your server-held signing key. | The configuration doesn't name you, or it pins another certificate to you, such as a certificate file you signed with before. | Another member signs, or the configuration is updated with you and your key's certificate. |
| Your account isn't linked to a trustee, so your key can't get its certificate; ask an administrator. | Your key needs its certificate for this document, and your account isn't linked to one of the server's trustees. | Ask an administrator to link your account; other signers can sign meanwhile. |
| You have already signed this request. | You already signed it. | Nothing: the next signer signs. |
