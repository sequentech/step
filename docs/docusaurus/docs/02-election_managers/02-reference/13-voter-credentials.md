---
id: voter_credentials
title: Voter Credentials
sidebar_position: 13
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

With the voter signing policy **With signature and voter credential**, every ballot is signed with a key that the voter's browser keeps and that page scripts cannot read, and it carries a **voter credential**: the platform's signed statement that this key belongs to a signed-in voter of the election event. The platform signs credentials with a key held in its HSM, and every ballot style publishes that key's public key. The ballot box casts a ballot only with both the signature and the credential.

Election events with **No signature** or **With signature** vote as before.

---

## Enabling the policy

1. Open the **Election Event** and go to the **Data** tab.
2. Set **Voter Signing Policy** to **With signature and voter credential**.
3. Save, then publish the ballots again in the **Publish** tab.

**Voter Signing Policy** is locked while **Receipts signed by the ballot box** is on. In an event that already has receipts on, turn them off, choose the policy, turn them on again, and save.

Publishing puts the credential issuer's public key, `voter_credential_issuer`, in every ballot style of the event. Publishing fails if the installation has no HSM service for voter credentials (see [For operators](#for-operators)).

The policy works with [ballot receipts](./13-ballot-receipts.md). Turning **Receipts signed by the ballot box** on keeps it, and the ballot box checks the signature and the credential when it receives the ballot at review.

---

## What voters see

When the review screen opens, the voter's device:

1. makes an ECDSA P-256 signing key that cannot be exported, one per election, kept in the page's memory;
2. signs the ballot with it;
3. asks the platform for a credential for its public key;
4. checks that the credential is signed by the issuer the ballot style publishes, for this election event and this key.

Until the device has done this, **Cast ballot** and **Audit ballot** are disabled. If it cannot, the error box shows the network or cast error text and both stay disabled. Going back to the ballot and continuing tries again.

An audited ballot carries the signature and the credential, so the ballot verifier can check them. Auditing also drops the browser's key, so the next ballot is signed with a new one.

Without ballot receipts, the ballot box checks the credential when the ballot is cast. A ballot cast more than 30 minutes after the review screen opened is refused, and going back to the ballot and continuing signs it again.

Demo ballots and elections decided by acclamation send nothing to the ballot box and are not signed.

---

## What the ballot box checks

When it casts a ballot, or receives one at review with ballot receipts on, the ballot box refuses with a client error a ballot:

- without a voter signature, or whose signature does not verify;
- without a credential;
- whose credential is not signed by the issuer key the ballot style publishes, or whose signature does not verify;
- whose credential is for another election event, another voter or another key than the one that signed the ballot;
- whose credential has expired, or is not valid yet.

A credential is valid for 30 minutes from its issue, and an issue time up to 60 seconds ahead of the ballot box's clock is accepted. Telephone votes are cast without a credential, because there is no voter device to hold the key.

---

## For auditors: verifying a credential

The ballot verifier checks the credential of an audited ballot against the issuer that the **published** ballot style names, never against one in the uploaded file. It checks the election event and the key. It does not check the validity period, since an audited ballot is checked after it was made.

When the published ballot style names a credential issuer, the verifier requires every audited ballot to carry the voter signature, the voter's public key and the credential, and refuses a ballot that lacks any of them. Demo ballots, which the Voting Portal does not sign, are exempt. Once the signature and the credential verify, the result screen shows:

- Voter signature: valid
- Voter credential: valid, issued by the event's published credential issuer

The credential names the voter only by an event-scoped hash, so these lines do not show who the voter is. In an election event whose ballot style names no issuer, a ballot without a voter signature is accepted, and a valid signature shows only the first line.

A credential has a `statement` and a `signature`. The ballot style publishes the issuer as `voter_credential_issuer`:

- `key_id`: `voter-credential/issuer`;
- `key_version`: the version of the HSM key;
- `public_key`: Base64 of the raw Ed25519 public key.

| Statement field | Value |
| --- | --- |
| `tenant_id` | The tenant's UUID |
| `election_event_id` | The election event's UUID |
| `voter_subject` | Hexadecimal SHA-256 of the identity the voter's ballots are stored under in the event (their pseudonym in a pseudonymous event) |
| `voter_signing_pk` | The voter's public key, as the ballot carries it |
| `issued_at`, `expires_at` | Unix time, in seconds |
| `issuer_key_id`, `issuer_key_version` | The issuer key that signed it |

The issuer signs `sequent-voter-credential-v1`, a zero byte, and the SHA-256 of these fields, each preceded by its length as an 8-byte little-endian integer: the domain `sequent-voter-credential-v1`, the tenant, the election event, the voter subject, the DER encoding of the voter's public key, `issued_at` and `expires_at` as 8-byte little-endian integers, the issuer key ID, and the issuer key version as a 4-byte little-endian integer. The `signature` is the Base64 of the Ed25519 signature.

The voter subject hashes, with the same length prefixes, the domain `sequent-voter-subject-v1`, the tenant, the election event and the voter's ballot identity.

---

## For operators

Harvest and Windmill, which issue credentials, publish the issuer key and check ballots, reach the HSM service with:

| Setting | Value |
| --- | --- |
| `VOTER_CREDENTIAL_HSM_URL` | The HSM service's URL. Blank: no event can require credentials. |
| `VOTER_CREDENTIAL_HSM_CA` | The CA certificate that signed the service's certificate |
| `VOTER_CREDENTIAL_HSM_CLIENT_CERT` | The client certificate presented to the service |
| `VOTER_CREDENTIAL_HSM_CLIENT_KEY` | That certificate's private key |

The HSM service makes the Ed25519 key `voter-credential/issuer` on first use and signs with it only for the purpose `voter-credential`.

To rotate the key, rotate it in the HSM service, then publish the ballots of every open event that requires credentials again, so that their ballot styles publish the new public key.
