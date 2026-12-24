---
id: admin_portal_tutorials_multi_attribute_password_login
title: Logging In Without a Username (Attribute + Password or Secret)
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

## Overview

By default, voters log in with a username and password. Some elections instead identify voters by
attributes they already know - a date of birth, a national ID - without asking them to remember a
separate username. This tutorial explains how to configure the **Multi-Attribute + Password Form**
authenticator so voters log in with one or more configured user attributes plus a password,
instead of a username. The password box can verify either the normal Keycloak password (the
default) or an explicitly configured encrypted voter attribute.

The authenticator finds every user whose configured attribute(s) match the submitted value(s) -
**all** configured attributes must match the same user - then checks the submitted password
against those candidates. With the default `REJECT_AMBIGUOUS` match policy, login succeeds only
when **exactly one** candidate's credential matches and that account is enabled and not locked out.

A single attribute like date of birth is not unique on its own (many voters share a birth date).
This still works: the authenticator collects every user with that birth date as candidates and
relies on the password to uniquely identify one of them. Configuring a second attribute (e.g. also
a national ID) narrows the candidate set before the password check, and is recommended whenever a
second identifying attribute is available.

To identify voters by attributes without any password on the page, leaving authentication to a
later step such as a one-time code, see
[Identifying Voters by Attributes Without a Username or Password](./103-admin_portal_tutorials_multi-attribute-identify-login.md).

> ⚠️ **We strongly advise against logging voters in with a date of birth and a PIN.** A date of
> birth is neither secret nor unique, so the login can't tell an outsider's attempt from a voter's.
> Every limit on wrong PINs for a birth date lets anyone lock out all voters born that day, and
> every looser limit lets them guess more PINs. No authenticator setting fixes both. Prefer an
> identifier unique to each voter (a voter ID, or attributes that together match one voter) and a
> long, random password or PIN. If a date of birth and PIN can't be avoided, use a long PIN (16
> digits or more), keep the realm's **Brute Force Detection** on, and add a
> [per-IP rate limit at the proxy](#rate-limiting-per-ip-address).

---

## Prerequisites

### Optional: use an encrypted voter attribute as the credential

The default **Credential verification policy** is `PASSWORD`; existing flows do not change.
To authenticate with a secret voter field instead of a Keycloak password:

1. Configure a custom User Profile attribute, such as `mysecret`, with `sequent.secret=true`,
   then populate it using the authorized voter editor or CSV importer. Do not enter plaintext
   directly into Keycloak's attribute editor.
2. Provision the same 64-character hex master key used by Harvest/Windmill in Keycloak's
   `MASTER_SECRET` environment variable. The supplied Compose configurations pass the single
   `MASTER_SECRET` deployment variable to all three services. If Harvest/Windmill use an external
   vault, inject that vault's existing master key into Keycloak, not a newly generated key.
   Recreate Keycloak after provisioning the environment variable. Receiving the key does not
   enable encrypted-attribute login by itself; ordinary `PASSWORD` verification remains the default.
3. On this authenticator's configuration, set **Credential verification policy** to
   `SECRET_ATTRIBUTE` and **Encrypted credential attribute** to `mysecret`. Keep ordinary
   identifying attributes in **User attributes to match**, not the secret attribute.
4. Keep **Multiple-candidate match policy** at `REJECT_AMBIGUOUS`. `FIRST_MATCH` is rejected in
   this mode. For IVR, set the same two options on **Multi-Attribute + Password Direct Grant**;
   its existing single `kind=secret`/`maps_to=password` input carries this credential.

For example, to ask for a date of birth and use `mysecret` as the password:

| Authenticator setting | Value |
|---|---|
| User attributes to match | `dateOfBirth` |
| Credential verification policy | `SECRET_ATTRIBUTE` |
| Encrypted credential attribute | `mysecret` |
| Multiple-candidate match policy | `REJECT_AMBIGUOUS` |

Use the exact attribute **name**, not its display label. The secret is the credential, not a lookup
attribute: do not add `mysecret` to **User attributes to match**. The
[secret-attribute setup guide](./99-admin_portal_tutorials_add-user-attributes-to-keycloak.md#protecting-a-voter-attribute-as-secret)
explains the required annotation, permissions and validator restrictions.

The form remains `login.ftl`, and voters enter the credential in the existing `password` field.
Credential placement, masking/show-hide, autofocus, and `credential-input-policy: "pattern"` keep
their existing behavior. Pattern formatting is presentation: store the exact submitted credential
(for digit patterns, the digits, not visual separators). Do not add a second input. A Keycloak
password is not required or consulted in this mode; password-reset and password-policy operations
still manage the separate Keycloak password and do not replace this encrypted attribute.

Verification decrypts only the selected attribute of bounded candidates, binds each envelope to
the tenant/event/voter/attribute, compares fixed-size SHA-256 digests in constant time, and examines
all stored values. It does not trim or change credential case. Missing, malformed or tampered
envelopes, missing/wrong keys, disabled/locked accounts and ambiguous matches fail closed without
password fallback. At most 100 stored values per attribute and 150 UTF-8 bytes per submitted
credential are accepted. Existing tuple throttling and Keycloak account brute-force protection
remain active; guessed credentials are never included in the tuple throttle key.

Treat this field as a login credential: anyone authorized to reveal or export it can impersonate
its voter. Choose high-entropy values, restrict secret-read/write access, enable realm brute-force
protection, and avoid sending it in report previews, logs or untrusted message transports.
Email/SMS delivery remains readable; declaring a secret does not encrypt the message. The explicit
[Console test transport](../02-reference/user-manual/templates/admin_portal_reference_user-manual_templates.md#test-only-console-delivery)
also prints decrypted values, so use only synthetic credentials when that transport is enabled.

### Standard prerequisites

- Access to the Keycloak Admin Console.
- The `sequent.message-otp-authenticator.jar` extension deployed in Keycloak's `providers/`
  directory (included in the Sequent Keycloak Docker image by default).
- The user attribute(s) you want to log in with must already exist in the realm's **User
  Profile** - see
  [Adding User Attributes to Keycloak](./99-admin_portal_tutorials_add-user-attributes-to-keycloak.md).
  If an attribute is configured there with **Input type** `html5-date` (e.g. a date of birth
  field), the login form automatically renders it as a native date picker too, matching what
  voters already see at registration. Most other User Profile annotations apply the same way; the
  page-specific exceptions are listed in
  [Configuring Login and Registration Fields](../02-reference/10-user-profile-login-registration-fields.md).
- **Date-valued attributes must be stored as `YYYY-MM-DD`** (e.g. `1990-01-05` for January 5,
  1990) - the same format the browser's native date picker always submits, so no reformatting is
  needed on the browser path.

---

## Step 1 – Create a Browser Flow with the New Authenticator

1. Navigate to **Authentication** → **Flows**.
2. Duplicate an existing browser flow (e.g. the realm's default `browser` flow) or create a new
   one, and give it a descriptive name such as `attribute password login`.
3. Inside the appropriate sub-flow, click **Add step**.
4. Search for **Multi-Attribute + Password Form** and add it.
5. Set the requirement to **ALTERNATIVE** (to offer it alongside other login methods already in
   the flow) or **REQUIRED** (to make it the only way to log in on that flow).

---

## Step 2 – Configure the Attributes to Match

1. Click **⚙ Config** (gear icon) next to the new step.
2. Give the config a descriptive alias, e.g. `attribute-login-dateOfBirth`.
3. Under **User attributes to match**, click **+ Add** and enter each user attribute name to
   require, e.g. `dateOfBirth`, then **+ Add** again for `nationalId` if you want a second
   attribute (all listed attributes must match the same user). These must be existing User
   Profile attribute names (see Prerequisites).
4. Optionally adjust the DoS-mitigation settings below (sensible defaults are pre-filled - see
   [Denial-of-Service Considerations](#denial-of-service-considerations)):
   - **Max candidates per request** (default `10`)
   - **Max failures per attribute-value combination** (default `10`)
   - **Failure window (seconds)** (default `60`)
   - **Max user-store rows per attribute lookup** (default `5000`)
5. Leave **Honor User Profile required attributes** off to keep every attribute listed above
   mandatory. Enabling it makes each field follow its User Profile **Required field** setting -
   see
   [Required fields](../02-reference/10-user-profile-login-registration-fields.md#required-fields).
6. Leave **Multiple-candidate match policy** at its default, `REJECT_AMBIGUOUS`, unless you have
   read and understood [Multiple-Candidate Match Policy](#multiple-candidate-match-policy) below -
   the alternative, `FIRST_MATCH`, is only safe when password uniqueness across every possible
   candidate is guaranteed.
7. Leave **Existing browser session policy** at `KEEP` for normal login flows. For a shared-device
   flow where each visit must allow a different user to sign in, select `TERMINATE_BEFORE_LOGIN`.
   Opening that login form then ends the user session attached to the browser before credentials
   are submitted. This policy works with both `PASSWORD` and `SECRET_ATTRIBUTE` credential verification.
8. Click **Save**.

---

## Step 3 – Bind the Flow to a Client

1. Navigate to **Clients** and select the client this login page applies to (e.g.
   `onsite-voting-portal`).
2. Open the **Advanced** tab → **Authentication flow overrides**.
3. Set **Browser Flow** to the flow you created in Step 1.
4. Click **Save**.

This keeps the change scoped to the client(s) you explicitly bind it to - every other client
keeps using the realm's default browser flow unchanged.

---

## Step 4 – Optional Page-Level Settings

Two realm attributes change how the login page this flow renders behaves. Both are set on the
election event realm rather than on the authenticator, and neither is required:

| Realm attribute | Default | Effect on this login page |
|---|---|---|
| `credential-field-position` | `LAST` | `FIRST` moves the password or PIN box above the attribute fields and gives it the page's initial focus - useful when a PIN from a voter letter is the main thing being entered. |
| `login-validation-policy` | `BROWSER` | `SERVER_ONLY` stops the browser from rejecting badly formatted values, so every submission reaches this authenticator and gets its generic message instead. |

Configuring Login and Registration Fields covers them in
[Putting the credential first](../02-reference/10-user-profile-login-registration-fields.md#putting-the-credential-first) and
[Who reports invalid formats on the login page](../02-reference/10-user-profile-login-registration-fields.md#who-reports-invalid-formats-on-the-login-page),
and explains where realm attributes are edited.

---

## Behavior Summary

| Scenario | Authenticator action |
|---|---|
| A configured attribute field is left blank | Generic "invalid credentials" error (no lookup performed). |
| No user matches all configured attributes | Generic "invalid credentials" error. |
| Exactly one candidate, correct password | Login succeeds. |
| Exactly one candidate, wrong password | Generic "invalid credentials" error - this attempt **is** counted toward that account's Brute Force Detection lockout, same as a standard login. With Brute Force Detection on, it does not count toward **Max failures per attribute-value combination**. |
| Exactly one candidate, currently locked out by Brute Force Detection | Generic "invalid credentials" error; the locked account cannot log in. |
| Multiple candidates share the configured attribute(s), and the password matches exactly one | Login succeeds as that user. |
| Multiple candidates match the password, with `FIRST_MATCH` | With the `PASSWORD` credential verification policy, login succeeds as the first candidate whose password matches; see [Multiple-Candidate Match Policy](#multiple-candidate-match-policy). With `SECRET_ATTRIBUTE`, the configuration is rejected and every login fails with the generic error. |
| Multiple candidates match the password with `REJECT_AMBIGUOUS`, or none do | Generic "invalid credentials" error - by default, when Brute Force Detection is on, the attempt is counted toward it for every candidate that is not locked out; see [Shared-Candidate Failure Policy](#shared-candidate-failure-policy). |

Authentication failures use a generic message rather than identifying the incorrect attribute or
credential. Dummy password-hash work on early rejection paths helps reduce timing differences;
it does **not** guarantee identical response times for an entire login request. In
`SECRET_ATTRIBUTE` mode, fixed-size digest comparison is constant-time, while database lookup,
the number of candidates and decryption still contribute to total request time.

> **Note on brute-force protection:** Keycloak's built-in per-account lockout engages as usual once
> resolution narrows to a single candidate - the same account that ends up locked out is also the
> one whose failed attempts get counted, matching how the standard username/password form behaves.
> When more than one candidate still shares the configured attribute(s), no single account can be
> blamed for a failed attempt; **Shared-candidate failure policy** decides how it is counted (see
> [Shared-Candidate Failure Policy](#shared-candidate-failure-policy)). In `PASSWORD` mode, locked
> accounts are excluded before password verification. In `SECRET_ATTRIBUTE` mode, enabled but
> locked accounts still participate in ambiguity detection: locking one account must not make a
> shared secret authenticate as another voter. A locked account itself can never authenticate, and
> when several candidates match, a secret that matches only a locked account gets the same generic
> error as any other failed attempt.
> Configuring more attributes narrows the candidate set before the password check, making the
> single-candidate (fully protected) case the common one; keep **Brute Force Detection** enabled
> at the realm level regardless.
>
> Voters who share the configured attribute(s) can log in at the same time without blocking each
> other: while several candidates match, their lockout state is read without reserving them in
> Keycloak's brute-force protector, and only the account that authenticates, or the only one still
> unlocked, is checked through it.
> Developers can verify this against a running environment with
> `packages/keycloak-extensions/message-otp-authenticator/src/test/integration/concurrent-shared-dob-login.py`.

---

## Denial-of-Service Considerations

Because this authenticator matches on attributes rather than a unique username, a single request
can legitimately resolve to many candidates (e.g. every voter born on a common date) - and each
candidate normally costs one password-hash comparison to rule out. Three independent settings
bound that cost per request, on top of Keycloak's standard Brute Force Detection:

- **Max candidates per request** (`maxCandidates`, default `10`): once the configured attributes
  match more candidates than this, the request fails generically without checking any of their
  passwords. This bounds the worst-case number of password hashes a single request can force,
  regardless of how many voters share the submitted attribute value(s).
- **Max failures per attribute-value combination** / **Failure window (seconds)**
  (`tupleMaxFailures` / `tupleFailureWindowSeconds`, defaults `10` / `60`): failures are also
  counted per distinct combination of submitted attribute values, independent of any single
  account, so repeated attempts with a common attribute value (e.g. a shared date of birth) can't
  keep forcing password hashes at full cost. Once a combination's failures reach the configured
  maximum within the window, further attempts against it are rejected without any user lookup at
  all, until the window elapses or a matching request succeeds (which clears the count). This
  throttle is tracked cluster-wide, so it can't be evaded by spreading requests across Keycloak
  nodes. A failure blamed on a single account counts here only when the realm's Brute Force
  Detection is off: with it on, that account's own lockout already limits guessing, and counting
  the failure here too would let anyone who knows a voter's values keep that voter out.
- **Max user-store rows per attribute lookup** (`maxAttributeLookupResults`, default `5000`): a
  hard ceiling on how many rows the underlying user-store query may return, applied before any
  candidate is even loaded into memory. This is deliberately much larger than **Max candidates per
  request** - it exists only to stop a truly pathological match (e.g. an attribute value shared by
  most of the realm) from pulling an unbounded number of rows from the database, not to replace the
  tighter candidate cap above. Keep it well above the largest realistic combined match count you'd
  expect a legitimate voter lookup to produce; setting it too low can make configuring a second
  identifying attribute (the recommended lever below) less effective at narrowing large buckets.

These limits are keyed on the values a request submits, which anyone can send, so they can't
separate an outsider's attempts from a voter's. Add a
[per-IP rate limit at the proxy](#rate-limiting-per-ip-address) as well.

Raising **Max candidates per request** trades this protection for looser matching (useful if a
single attribute alone is expected to match unusually large groups); lowering the failure
threshold or widening the window trades convenience for tighter DoS protection. Configuring a
second identifying attribute (see [Step 2](#step-2--configure-the-attributes-to-match)) is
generally the better lever - it keeps genuine candidate sets small without needing to loosen these
guards.

If PINs or passwords used with this authenticator are short (e.g. a numeric PIN), do **not**
compensate for guessability by weakening the password hash algorithm - that only makes offline
cracking easier if hashes ever leak. Use the settings above instead; they bound CPU cost without
touching hash strength.

---

## Shared-Candidate Failure Policy

When the submitted attribute value(s) still match more than one enabled account that is not locked
out, a failed attempt can't be attributed to a single account. **Shared-candidate failure policy**
(`sharedCandidateFailurePolicy`) decides how it is counted:

- **`CHARGE_VIABLE_CANDIDATES`** (default): when the realm has Brute Force Detection on, the failed
  attempt counts toward it for every one of those accounts, so each of them follows the realm's
  lockout settings exactly as it would behind the standard username/password form. With Brute Force
  Detection off, no account is charged and only **Max failures per attribute-value combination**
  limits repeated failures. Successful logins are never counted against
  the other voters who share the same values, and voters who share them can still log in at the
  same time.
- **`TUPLE_ONLY`**: no account is charged; only **Max failures per attribute-value combination**
  limits repeated failures for those values.

With the default, a voter who mistypes their password also adds a failure to the other voters who
share the same attribute value(s), and enough failures can lock them all out, as the realm's
**Brute Force Detection** settings (failure factor, wait increment, maximum wait and permanent
lockout) determine.
Prefer tuning those realm settings, or configuring a second identifying attribute so that fewer
voters share the same values, over switching to `TUPLE_ONLY`. Existing authenticator
configurations that don't set this option use the default.

The same applies to an outsider: with the default, a few wrong attempts for a shared value can
lock out every voter who shares it. A [per-IP rate limit at the proxy](#rate-limiting-per-ip-address)
slows one source down, but doesn't stop it from doing that.

---

## Rate Limiting per IP Address

The limits above can't tell who sends a request. A limit per client address slows down an outsider
who uses up the attempts of the voters they target, but it's a mitigation, not a guarantee: with
Brute Force Detection on, the accounts that share a value lock after the realm's failure factor,
which can take fewer attempts than the address limit allows, and earlier failures and attempts
from other addresses count toward it too. Configure it in the reverse proxy or CDN in front of
Keycloak, for example as a Cloudflare rate limiting rule:

- **Requests:** `POST` to `/realms/<realm>/login-actions/authenticate` (this login form) and to
  `/realms/<realm>/protocol/openid-connect/token` (Direct Grant, used by IVR), prefixed with
  Keycloak's relative path if it has one (for example `/auth`).
- **What to count:** on the token endpoint, only failed attempts (`400` and `401` responses). On
  the form, every submission: a failed attempt and the next step of a successful one can both
  answer `200`.
- **Per client address**, with the proxy's NAT-aware option if it has one: voters at a polling
  station, a kiosk or behind a mobile carrier can share one address.
- **Starting values:** block an address for 10 minutes after 20 counted requests within 10
  minutes, then adjust to the traffic the election expects.
- **Every hostname that serves Keycloak.** A hostname that bypasses the proxy, such as one for
  client-certificate login, needs an equivalent limit at its own ingress, or should require a
  client certificate so that only enrolled devices reach it.
- **IVR:** the IVR service calls the token endpoint from its own addresses, so a per-IP limit can't
  tell callers apart there. Exempt those addresses and limit attempts per caller in the IVR
  instead - see
  [DOB + PIN Authentication (Direct Grant)](../../07-developers/12-ivr/dob-pin-direct-grant-authenticator.md#rate-limiting-per-ip-address).

---

## Multiple-Candidate Match Policy

When more than one candidate shares the configured attribute value(s) (e.g. several voters born on
the same date), **Multiple-candidate match policy** governs how the submitted password picks one:

`SECRET_ATTRIBUTE` mode requires `REJECT_AMBIGUOUS`; the `FIRST_MATCH` option below applies only
to ordinary `PASSWORD` verification.

- **`REJECT_AMBIGUOUS`** (default): checks every candidate's password. Only succeeds if the
  submitted password matches **exactly one** of them; if it matches more than one, the request
  fails generically, the same as if none had matched.
- **`FIRST_MATCH`**: succeeds as soon as **any** candidate's password matches, without checking
  whether another candidate would also have matched. Cheaper (stops at the first hit instead of
  hashing every candidate), but only correct under one condition.

> ⚠️ **Security warning:** `FIRST_MATCH` is only safe to enable when **password uniqueness across
> every candidate a request could ever match is guaranteed** - for example, passwords assigned
> centrally and never reused, with no possibility of two voters who share an attribute value also
> sharing a password. If two candidates in a matched set share the same password, **which one
> authenticates is unspecified** - meaning one voter could end up authenticated as a different
> voter's account. If you cannot guarantee password uniqueness across candidates, leave this at
> `REJECT_AMBIGUOUS`.

Enabling `FIRST_MATCH` does not change anything about the DoS mitigations above - the candidate cap
and per-tuple throttle still apply exactly the same way regardless of match policy.
