---
id: settings_integrations
title: Integrations
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


## Overview

Integrations with third party software. API keys, configurations, etc.


## Google meet

Credentials related to the action button `GENERATE GOOGLE MEET` at Election Event > DATA.

### Google Calendar Service Account key.
Paste the whole Service Account key in the input field.
To generate such a key you can visit the [Google API documentation](https://developers.google.com/workspace/guides/create-credentials#service-account) or contact your system administrator for assistance.

### Google Calendar Authentication Email. 
Email address used for authentication that should be in the same workspace as the 
Service Account key.
**Note:** This email will appear as the organizer of the meeting.

## Vote notifications

The platform can tell a system outside it that a voter has voted: it sends
that system a signed notification when the voter has cast every ballot
available to them in an election event or, if the election event says so,
when they cast a ballot in each election. This section is shown to users
with the `vote-notification-write` permission.

### Turning notifications on

Notifications are off until two policies turn them on:

1. **Vote notifications** in this section. It is the tenant's main switch:
   while it is disabled no election event of the tenant notifies, and the
   receiver's settings and the signing keys are kept.
2. **Vote notifications** in the **Data** tab of each election event that
   must notify, under **Advanced Configurations**. It also chooses what is notified of: **All ballots cast**
   or **Each election**. See
   [the election event's data](../../02-election-event/03-election_management_election-event_data.md).

A vote is notified of only when both are on when it is cast. A vote cast
while either is disabled is not notified of, unless the voter votes again
once both are on. Turning a policy off stops the notifications that were
still being retried. Those of both kinds can be [sent
later](#sending-notifications-again).

### Receiver

| Field | Meaning |
|---|---|
| Endpoint | The HTTPS address notifications are sent to. |
| Issuer | The name of the platform the receiver expects in the notification. |
| Audience | The name of the receiver it expects in the notification. |
| Retry window | For how many seconds a notification that could not be delivered is sent again, counted from the vote. At least 300, five minutes. |
| `401` codes to retry | The error codes of the receiver's `401` answers that are worth sending again. Leave it empty to send every `401` again. When an empty list was stored outside the portal, no `401` is sent again, and the text below the field says so. |
| Trusted certificates | The receiver's certificate in PEM, when it is self-signed or issued by a private authority. |

The settings are checked when they are saved, and settings a notification
could not be sent with are refused with the reason. An endpoint that is not
allowed, or a short retry window, never stops you from turning notifications
off.

### Signing keys

Every notification is signed with a key of the tenant, and the receiver
verifies it with the key's public part. To add a key:

1. Create the key pair on your own computer:

   ```bash
   openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out key.pem
   ```

2. Select **Import key**, give the key an ID and the time it starts
   signing, and choose the private key file.
3. Save the settings before you leave the page. The key signs from its
   start time.
4. Copy or download the public key and send it to the receiver, with its
   SHA-256 fingerprint so they can check it arrived unchanged.
5. Delete the private key file from your computer.

The private key is stored in the platform's secrets as soon as it is
imported. It cannot be read back, and a key ID cannot be imported twice: if
you left the page without saving the settings, import the key again with
another ID. To replace a key, import a new one with a later start time: the
new key signs from then on, and the old one stays in the list unused.

A key shown without a fingerprint could not be read, and signs nothing. Save
the settings first: this corrects stored settings that could not be read, or
says what is wrong with them. If the fingerprint is still missing, the private
key is not in the platform, as when its database was restored in another
environment. Import it again with the same ID. If the ID is refused because it
exists, import a new key.

### Status and reconciliation

Choose an election event to see how many of its notifications are pending,
delivered, failed and expired, how many votes were not notified of because
notifications were off, and when the oldest pending vote was cast.
**Download reconciliation** downloads a signed document listing every
notification the votes of the election event give, delivered or not, for the
receiver to compare with the ones it received. The list of election events
also needs the `election-event-read` permission.

### Sending notifications again

Notifications that were not sent can be sent later, for example once the
receiver has corrected what made it refuse them. Choose the election event
under **Delivery status**, select **Send again** and choose which:

| Option | Votes |
|---|---|
| Failed | The receiver refused their notification, or the voter had no username. |
| Expired | Their notification was not delivered within the retry window, or the vote was not confirmed within it. |
| Notifications off | They were cast while notifications were off, or their notification was pending when they were turned off. |

Both policies must be on. A task then starts and schedules the notifications,
those of about 6,000 voters for each minute. Its log says when the last ones
are due. Following the task needs the `tasks-read` or the `admin-user`
permission. Each notification is retried for a whole retry window. The
receiver can get a notification it already had: it has the same ID.
