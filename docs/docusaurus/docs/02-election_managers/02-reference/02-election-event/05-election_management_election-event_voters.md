---
id: election_management_election_event_voters
title: Voters
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


This section displays the currently configured voters for this Election Event.

### Overview

This tab displays and manages voters. The table lists all currently configured voters.

- **Columns**: Enable/Disable which columns are displayed in the table.
- **Add Filter**: Create a text filter by column.
- **Add**: Provide a voter’s information and add them to the Election Event.
- **Import**: Import voters using a CSV file.
- **Export**: Export the list of voters as a CSV file.
- **Send**: Message voters using the **Send Notification** tab.
- **Custom Filters**: Use preset custom filters.
  - These filters can be defined under:  
    `Election Event > Data > Advanced Configuration`

#### Elections column

The **Elections** column shows the Elections each voter is authorized for. It appears when the voter profile has the `authorized-election-ids` attribute.

- A voter whose attribute lists Elections shows those Elections. Each value is matched to an Election by its external ID, or by its ID when the Election has no external ID.
- A voter without the attribute, or whose attribute is empty or holds only null values, shows every Election linked to their Area, because that voter is authorized for all of them. A null value next to listed Elections is ignored.
- A voter who has no listed Elections and no Area shows no Elections. A voter with listed Elections shows them with or without an Area.

See [Restricting voters to specific Elections](../03-election/04-election_management_election_voters.md#restricting-voters-to-specific-elections) for how the attribute works.

---

### Actions

The **Actions** column provides options to interact with voter records:

- **Send**: Send a notification to the voter.
- **Edit**: Modify voter details or change their assigned Area.
- **Delete**: Remove the voter from the system.
- **Manually Verify**: Confirm voter's identity (see below).
- **Change Password**: Update the voter's password (see below).
- **User’s Logs**: View actions performed by the voter.

---

#### Adding and editing a voter

Fields are checked as they are left. One that is required and left empty, or whose value breaks a
limit configured for that attribute, is marked and explains what it expects, and the voter cannot be
saved until it is corrected. Where an attribute sets a limit worth knowing in advance, it is stated
under the field before it is reached.

If a voter still cannot be saved, the editor stays open with the values as entered, so nothing has to
be typed again, and reports why. Where the rejection concerns particular fields, each one is named
along with the rule it broke — up to ten of them, with any beyond that counted rather than listed.

Limits come from the attribute's configuration in Keycloak; see
[Adding User Attributes to Keycloak](../../01-tutorials/99-admin_portal_tutorials_add-user-attributes-to-keycloak.md)
for how they are set and which ones the portal states up front.

---

#### Send Notifications

Use this tab to send notifications to voters through various methods, schedules, and templates.

- **Audience**: Define who the notification is for.
- **Schedule**: Set when the notification will be sent.
- **Communication Template**: Choose a preset message template.
- **Communication Method**: Email / SMS.
- **Communication Type**: Type of content (if applicable).
- **Template Alias**: Name of the preset template.
- **Email Subject**: Only applicable for email.
- **Message Body**: Plain or rich text to be sent.

---

#### Manual Verification

Confirm the voter's identity without requiring additional verification steps.

- A popup dialog will appear.
- Scanning the generated downloadable QR Code allows the voter to:
  - Set their password
  - Verify themselves
  - Bypass the KYC process
- Once complete, the voter will be eligible to vote.

---

#### Change Password

Change the voter's password.

- **Password and Repeat Password** must match.
- Enabling the **Temporary** radio button will require the voter to change their password on next login.

---

#### User’s Log

View logs of all actions performed by the voter.

### Additional User Data Fields

You can add additional fields like the voter's birthday or sex. [Check out the tutorial for that](../../01-tutorials/99-admin_portal_tutorials_add-user-attributes-to-keycloak.md).

**Important:** Additional attributes for voters must be added before the enrollment process. For instance, if the sex attribute is not added, this trait will not be reflected in the reports and statistics.

### External system (i.e. Datafix) API client credentials

The external-system voter API authenticates with the `datafix-account` Keycloak
client of the tenant realm, using the client credentials grant. The client
secret is a credential, so follow these rules:

- Create the client in Keycloak and let Keycloak generate its secret
  (Clients, `datafix-account`, Credentials, Regenerate). Never import a client
  export file that carries a fixed `secret` value, and never commit one to a
  repository.
- Give the generated secret to the external system through a private channel.
- If a client in a realm was ever created from an export file with a fixed
  secret, regenerate its secret and give the new one to the external system.
  The voter synchronization pauses until the external system uses the new
  secret. Voting and tally are not affected.
- To check a realm, request a `client_credentials` token for `datafix-account`
  with the old secret. It must fail with `unauthorized_client` where the client
  exists and with `invalid_client` where it does not.

### External system (i.e. Datafix) voter-list reconciliation

Users with the `election-event-voter-list-reconciliation` permission can open
the reconciliation wizard from the Voters tab. Run reconciliation only during
an agreed external-system freeze window:

1. Upload the complete external-system reconciliation CSV. The first line must
   be the `#META` line and file channels must be uppercase.
2. Review the external-system and Sequent tables. If the external-system table
   is non-empty, download its patch, have the external system apply it, and
   upload the newly generated reconciliation file. Never apply the Sequent
   side first.
3. When the external-system table is empty, review the category totals and
   explicitly apply the Sequent changes.
4. Review the row-failure table. A completed apply can contain rows that were
   safely rejected; these are business-level reconciliation results, not a
   failed background task. Resolve them and retry the same `Sequence`.
5. Upload the last file again as a diff-only convergence check. Both tables
   must be empty before the round is considered converged.
6. Compare the source and patch hashes with the electoral logs before ending
   the freeze.

Apply only accepts a review that the server generated for the same election
event, and checks its documents against the hashes recorded when it was
generated. A review generated before an upgrade that introduced these hashes
cannot be applied: upload the same file again to generate a new review.

An Internet ballot that is still `in-progress` is deliberately reported as a
row failure. During a hard-down external-system freeze it cannot resolve
because the review beat must reach the external system. If all remaining
failures have this cause, complete the freeze hash checks, restore
external-system connectivity, wait for the review beat to resolve the
ballots, and retry the same `Sequence`. Apply-time snapshot validation
prevents that retry from overwriting voter data changed in the meantime.

Both the real-time `/unmark-voted` operation and file reconciliation clear the
voted-channel marker. They only re-enable a voter when the corresponding
`MarkVoted` operation owns the disable. An independent administrator disable
and its comment are preserved, but the channel is still cleared so the voter
does not remain permanently blocked in an unresolved external-system state.
The administrator can then decide separately whether the account should be
re-enabled.

The task result shows at most the first 1,000 apply-time row-failure details
and always reports the complete failure count. Resolve the common cause and
retry the same `Sequence` to reveal any remaining failures.

#### Capacity validation

Before production use, UAT must exercise the largest expected voter roll,
including a first synchronization where most voters are additions. For a
100,000-voter test, record the generated envelope and audit-artifact sizes,
backend peak memory, browser peak memory, wizard rendering responsiveness, and
total Keycloak apply duration. These measurements determine the operational
batch size and freeze-window duration for that deployment.

### External system (i.e. Datafix) VoterView connection

The `datafix:voterview_request` annotation of the election event holds the
VoterView endpoint `url`, the `usr` and `psw` credentials and the
`county_mun` code.

The optional `transport_policy` field of that annotation sets which URL
schemes are accepted:

- `https-only` (default): the `url` must use `https`.
- `allow-plaintext`: the `url` may use `https` or `http`. Use it only for test
  endpoints.

For example:

```json
{
  "url": "https://voterview.example.org/service.asmx",
  "usr": "user",
  "psw": "password",
  "county_mun": "county",
  "transport_policy": "https-only"
}
```

A request whose `url` does not match the transport policy is not sent.
VoterView redirects are not followed, and responses larger than 1 MiB are
rejected.
