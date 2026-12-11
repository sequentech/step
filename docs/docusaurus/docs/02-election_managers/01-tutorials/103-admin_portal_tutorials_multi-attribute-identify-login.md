---
id: admin_portal_tutorials_multi_attribute_identify_login
title: Identifying Voters by Attributes Without a Username or Password
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

## Overview

The **Multi-Attribute User Identification Form** finds a voter from one or more attributes they
already know - a date of birth, a national ID, a member number - with no username and no password
on the page. It is the passwordless counterpart of the
[Multi-Attribute + Password Form](./101-admin_portal_tutorials_multi-attribute-password-login.md):
it shares the same attribute lookup, but instead of checking a password it only identifies the
voter and hands them to the next step of the login flow.

Like Keycloak's own **Username Form**, it identifies, it does not authenticate. A later step must
check something only the voter has, for example a one-time code sent by SMS or email, a password
or a security question. Without one, anyone who knows a voter's attribute values logs in as them.

> ⚠️ **Always follow this step with a step that checks a credential.** Keycloak does not enforce
> it, just as it doesn't for the Username Form. A flow that ends after this step logs voters in on
> their attribute values alone.

A Direct Grant variant, **Multi-Attribute User Identification (Direct Grant)**, does the same for
IVR and other Direct Grant clients - see [Direct Grant (IVR)](#direct-grant-ivr).

---

## Prerequisites

- Access to the Keycloak Admin Console.
- The `sequent.message-otp-authenticator.jar` extension deployed in Keycloak's `providers/`
  directory (included in the Sequent Keycloak Docker image by default).
- The user attributes you want to identify voters with must already exist in the realm's **User
  Profile** - see
  [Adding User Attributes to Keycloak](./99-admin_portal_tutorials_add-user-attributes-to-keycloak.md).
  Their User Profile annotations shape the fields the same way as on the password form - see
  [Configuring Login and Registration Fields](../02-reference/10-user-profile-login-registration-fields.md).
- **Date-valued attributes must be stored as `YYYY-MM-DD`.**
- **The attributes together must single out one voter.** Unlike the password form, there is no
  password to tell apart voters who share the submitted values, so a combination that matches two
  voters identifies neither. A date of birth alone is never enough; combine it with an attribute
  unique to each voter.

---

## Step 1 – Create a Browser Flow

1. Navigate to **Authentication** → **Flows**.
2. Duplicate the realm's `browser` flow, or create a new one, and give it a descriptive name such
   as `attribute identify login`.
3. Inside the forms sub-flow, click **Add step**, search for **Multi-Attribute User
   Identification Form** and add it. Set it to **REQUIRED**.
4. Add, after it and in the same sub-flow, the step that authenticates the voter, also
   **REQUIRED** - for example Sequent's message OTP authenticator, Keycloak's **OTP Form** or
   Keycloak's **Password Form**.

---

## Step 2 – Configure the Attributes to Match

1. Click **⚙ Config** next to the identification step and give the config an alias, e.g.
   `identify-dateOfBirth-memberId`.
2. Under **User attributes to match**, add each user attribute name, e.g. `dateOfBirth` and
   `memberId`. All of them must match the same voter.
3. Optionally adjust the limits (defaults are pre-filled - see
   [Protection against guessing](#protection-against-guessing)):
   - **Max failures per attribute-value combination** (default `10`) and its **Failure window
     (seconds)** (default `60`)
   - **Max failures per client address** (default `50`) and its **Client address failure window
     (seconds)** (default `900`)
   - **Max user-store rows per attribute lookup** (default `5000`)
4. **Honor User Profile required attributes** and **Existing browser session policy** work as on
   the password form - see
   [Step 2 of that tutorial](./101-admin_portal_tutorials_multi-attribute-password-login.md#step-2--configure-the-attributes-to-match).
5. Click **Save**.

Then bind the flow to the client it applies to, as in
[Step 3 of the password tutorial](./101-admin_portal_tutorials_multi-attribute-password-login.md#step-3--bind-the-flow-to-a-client).

---

## What Voters See

The login page shows only the configured attribute fields. There is no password box and no
"Forgot password?" link, whatever the realm's `credential-field-position` and
`credential-input-policy` attributes say: both only apply to a page that collects a credential.

Every failure shows the same message, `invalidCredentialsMessage` (the one the password form
uses), whether no voter matched, several did, the account is disabled or it is locked out. The
message never says which, so the page can't be used to find out whether some combination of
values belongs to a voter.

---

## Behavior Summary

| Situation | Result | Event logged |
|---|---|---|
| Exactly one enabled voter matches and isn't locked out | Identified, next step runs | — |
| No voter matches, or only disabled ones | Generic error | `user_not_found` |
| Several enabled voters match | Generic error | `user_not_found` |
| The one matching voter is locked out by Brute Force Detection | Generic error | `user_temporarily_disabled` / `user_disabled` |
| A required field is blank | Generic error | `user_not_found` |
| Throttled (see below) | Generic error, no lookup | `user_not_found` |

No failure is charged to any account, because no secret was checked: charging the matching voter
would let anyone who knows their attribute values lock them out. Brute Force Detection still
applies to the credential step that follows. A successful identification doesn't clear the
voter's failure count either; only that credential step can.

---

## Protection Against Guessing

Without a secret, every attempt tests whether a combination of values belongs to a voter. Three
limits bound how fast that can be done:

- **Per combination** - failures for the same values, counted for every outcome above. Bounds
  repeated tries of one combination.
- **Per client address** - failures from one address, whatever values it sends. Bounds how many
  different combinations one client can try. Voters behind a shared address (a polling station, a
  campus or a mobile carrier) count together, so keep it well above what they would produce. `0`
  turns it off. The address is the one Keycloak sees, which follows `X-Forwarded-For` only when
  Keycloak is configured with `proxy-headers`. Addresses are stored hashed.
- **Response time** - every failure performs the same password-hash computation, so a failure
  that found a locked-out voter takes as long as one that found nobody.

Both counters live in Keycloak's single-use object store (replicated across Keycloak nodes) and
reset when their window passes without a new failure. A proxy-level limit per address, as
described in
[Rate Limiting per IP Address](./101-admin_portal_tutorials_multi-attribute-password-login.md#rate-limiting-per-ip-address),
remains the first line of defence.

---

## Direct Grant (IVR)

**Multi-Attribute User Identification (Direct Grant)** (provider ID
`multi-attribute-identify-direct`) identifies a caller from Direct Grant (`grant_type=password`)
parameters. It reads the same IVR field configuration as the
[DOB + PIN Direct Grant authenticator](../../07-developers/12-ivr/dob-pin-direct-grant-authenticator.md)
(`field`, `max_digits`, `kind`, `maps_to`, `prompt_key`, `date_format`), with one difference:
**every field's `kind` must be `identifier`**. A `secret` field, a `kind` list whose length differs
from `maps_to`, or an empty configuration is a misconfiguration: the step logs an error with the
config alias and rejects every request.

Put it first in the Direct Grant flow, **REQUIRED**, and follow it with a step that checks a
credential, such as Keycloak's **Password** (`direct-grant-validate-password`) or **OTP**
(`direct-grant-validate-otp`). The IVR then collects that credential's value as a separate
`secret` field of the credential step.

Every failure returns the same `invalid_grant` / `Invalid user credentials` response, and no
account is charged, as on the browser form. The event log records `invalid_user_credentials`, or
`user_temporarily_disabled` / `user_disabled` when the one matching caller is locked out.

**Max failures per client address defaults to `0` (off) here.** The IVR service sends every
caller's attempt from its own few addresses, so a per-address limit would lock out every caller
at once. Limit attempts per caller in the IVR instead. Turn it on only for a Direct Grant client
that callers reach directly.
