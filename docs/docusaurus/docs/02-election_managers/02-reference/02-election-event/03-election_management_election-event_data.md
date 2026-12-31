---
id: election_management_election_event_data
title: Data
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


The Data tab is similar across multiple entities in the system (Election Events, Elections, Contests, and Candidates). In this tab, you can configure the main values of each entity. Specifically for Election Events, all related data can be managed here.


## Actions buttons in the Election Event Data Tab

- **Export**: Export election event data.
- **Import candidates**: Import candidates for the election event.
- **Google meet**: Generate google meet link and create event in google calendar.


## Sections in the Election Event Data Tab

Each section serves a specific purpose and provides a comprehensive breakdown of information:

- **General**: Includes basic details.
- **Dates**: Start and End dates of the election event.
- **Language & Region**: Supported languages for this event, and how it writes numbers.
- **Ballot Design**: Custom ballot features including design, logos, links, and more.
- **Voting Channels Allowed**: Applicable voting methods.
- **Custom URLs Prefix**: Define custom URLs for the Voting / Enrollment portals and SAML endpoint.
- **Support Materials**: Documents available in the Voting Portal for voters to review.
- **Advanced Configurations**: Enable system lockdown, Voting Portal session timeout, and forced logout.

Detailed descriptions of each section are provided below.

---

## General

Set up basic details and configure multilingual names for your Election Event.

- **Languages Tabs**: Configure how your Election Event appears in different languages in the Voting Portal.
- **Name**: Enter the official name of your Election Event.
- **Alias (optional)**: Internal alias used only in the system's side menu.
- **Description (optional)**: Provide a description for your Election Event.
- **Permission Label (optional)**: Restrict this Election Event to the admin users who carry the label. Shown only to users with the `permission-label-write` permission. See [Assigning a Permission Label to an Election Event](#assigning-a-permission-label-to-an-election-event).

### Assigning a Permission Label to an Election Event

A permission label on an Election Event controls which Admin Portal users can access it. To assign one, open the Election Event's **Data** tab, expand **General**, enter the label in **Permission Label** (below the language tabs) and select **Save**. Clearing the field removes the label. Editing the field requires the `permission-label-write` permission, and saving the event requires `election-event-write`.

- **What it restricts**: the Election Event and everything that belongs to it: its Elections, Areas, documents, scheduled events, tasks and voters. Only admin users whose **Permission Label** attribute contains the label see or modify them.
- **Elections inside the event**: an Election is reachable only when both its own label (if any) and the label of its Election Event allow it.
- **No label**: an Election Event without a label is visible to every admin user of the tenant.
- **Labels you can assign**: you can only set a label that your own user carries. If you save any other label, the Admin Portal shows an error (**check constraint of an insert/update permission has failed**) and the label is not saved. To use a new label, first add it to your own user, as described in [Assigning a Permission Label](../03-election/03-election_management_election_data.md#assigning-a-permission-label), then save the event.

:::warning
Once an Election Event carries a label, admin users without that label no longer see it or anything inside it, including admin users with no labels at all. Make sure at least one admin user carries every label in use.
:::

**Recovering an event whose label no admin carries**: add the label to the **Permission Label** attribute of an admin user in Keycloak (in the tenant realm, edit the user's attributes and add the label to `permission_labels`). That user sees the event again after signing in anew, and can then change or clear the label.

## Language & Region

Manage language options for your Election Event, and how it writes numbers. The selected languages will be available for elections within this event.

- Use radio buttons to select the languages available.
- Set the default language by selecting **Default** next to the appropriate language.
- **Language Detection Policy**: 
  Affects the default language in the Voting Portal.
  - **Browser Detect**: The default language will be determined by the browser.
  - **Force Default**: The default language will be the one selected as **Default**.
- **Number Format Policy**: How the event writes vote counts, totals and
  percentages. It applies to the results and dashboards in the Admin Portal,
  to the Voting Portal, to the results website and to the generated result
  reports, in PDF and HTML. Each option shows how it writes 1234567.89:
  - **1,234,567.89** (`comma-period`): comma thousands separator and period
    decimal separator. This is the default, and Election Events created
    before this setting existed use it.
  - **1.234.567,89** (`period-comma`): period thousands separator and comma
    decimal separator.
  - **1 234 567,89** (`space-comma`): space thousands separator and comma
    decimal separator.
  - **1 234 567.89** (`space-period`): space thousands separator and period
    decimal separator.
  - **1’234’567.89** (`apostrophe-period`): apostrophe thousands separator and
    period decimal separator.

  An Election Event imported from a newer version can name a format this
  version doesn't know. It is listed as **Unknown format**, its numbers are
  written with the default format, and the Election Event keeps it until
  another format is chosen.

  The spaces are no-break spaces, so a number is never split across two lines.
  Machine-readable files such as CSV, JSON and EML exports always use plain
  numbers. Report templates write figures with the `format_u64` and percentage
  helpers, which follow this setting. A custom template that prints a figure
  without them shows it unformatted.

## Ballot Design

Manage how the ballot appears in the Voting Portal.

- **Disable Ballot Audit Support**: Enable or disable the ability for voters to verify ballot encryption.
- **Skip Election List Screen**: Skip election selection in the portal.
- **Show User Profile**: Show user profile information in the Voting Portal.
- **Show Cast Vote Logs Tab**: Policy to enable the CastVote Immutable logs in the Ballot Locator.
- **Public ballot lookup**: **Disabled** (the default) or **Enabled**. With **Enabled**, anyone holding a Ballot ID can check, without logging in, whether that ballot is recorded in the ballot box. The answer is only "found" or "not found"; it shows nothing about the ballot's content or the voter. The Ballot ID link and QR code on the Confirmation screen and on the receipt then open this public check instead of the Ballot Locator that needs a login. A ballot that was audited is never found, because auditing spoils it instead of casting it. Each link checks only its own election, so a voter with ballots in several elections must use the link or QR code of the receipt they want to check. The public page learns this setting from the event's published configuration, so after enabling it, generate and publish the ballots again right away: receipts link to the public page as soon as the setting is saved. Disabling it stops the check at once, and the links already handed out open a page that says the check is not available.
- **Logo URL (optional)**: Provide a link to a logo to display.
- **Browser tab icon URL (optional)**: A link to the icon shown in the browser tab of the Voting Portal. It must be an `http` or `https` address, or a path served by the Voting Portal itself (such as `/icon.svg`).
- **Browser tab title (optional)**: The title shown in the browser tab of the Voting Portal. Without one, the tab reads "Voting Portal".
- **Platform branding**: **Show** (the default) or **Hide**. With **Hide**, the Voting Portal leaves out the platform's own logo and tab icon where the event sets none, the "powered by" footer and the version label. See [Branding from the first page](../09-voting-portal-custom-css.md#branding-from-the-first-page).
- **Redirect Finish URL (optional)**: Redirect users to a URL after completing voting.
- **Custom CSS**: Apply custom styles to the ballot design. Ballot error and warning messages expose stable CSS classes that can be targeted here — see [Styling Ballot Errors and Warnings with Custom CSS](../08-ballot-errors-custom-css.md).

:::note
The Voting Portal reads the browser tab icon, the tab title, the platform branding policy and the public ballot lookup policy from the event's published ballot. After changing them, publish the ballot again for voters to see the change.
:::

## Voting Channels Allowed

Define the voting methods available for this Election Event.

- Use radio buttons to enable applicable voting channels.
- **Online**: Main remote voting channel. Starting/closing Online also governs Early Voting lifecycle (see below).
- **Kiosk**: In-person device-based voting. Its status is independent from the others.
- **EARLY_VOTING**: Enables an early voting period prior to the Online voting window for voters whose Areas have Early Voting enabled.
  - Appears only if allowed here; when started in Publish, only voters assigned to Areas with the Early Voting policy enabled can vote.
  - Online channel governs Early Voting:
    - When Online is started or closed, Early Voting will automatically close if it was enabled.
    - Early Voting cannot be started once Online voting has been started (and thereafter).
  - If a channel that is already started is later manually disallowed in this section, no immediate action is taken; action buttons remain disabled until the channel is allowed again.

## Custom URLs Prefix

Create custom URL prefixes for the Voting and Enrollment portals, and SAML endpoint.

- Input the desired prefix for each endpoint.

**Examples:**

- Input "myelection" into **Login**:  
  URL becomes `https://myelection.sequent.vote`
- Input "enrollment" into **Enrollment**:  
  URL becomes `https://enrollment.sequent.vote`

## Support Materials

Provide documents that voters can access in the Voting Portal.

- **Support Materials Activated**: Enable or disable additional support documents.
- **Add**: Attach documents with the following fields:
  - Title
  - Subtitle
  - **Is Hidden**: Controls visibility in the portal
  - Drag and drop the file
  - Save

## Advanced Configuration

Configure advanced system behaviors for this Election Event.

- **Contest Encryption Policy**:
  - **Single Contests**: Encrypt contests individually.
  - **Multiple Contests**: Encrypt multiple contests together to enable ballot-level audit.
- **Lockdown Status**: When enabled, no changes can be made to this Election Event. This action is irreversible.
- **Convert tally reports to PDF**: **Convert** (the default) or **Don't
  convert**. After each tally, every results report is also converted to PDF
  and the tally archive is exported with them. The tally writes one report per
  area and contest, so in an event with many areas this conversion can take
  longer than the tally itself. With **Don't convert** the reports stay in HTML:
  results, the results database and the exported archive are otherwise the
  same, and the archive simply has no PDFs. Each tally uses the value set when
  it was started.
- **Tally reports**: **All reports** (the default) or **Without area
  reports**. Each tally renders one report per contest and one per election,
  and also one per area and contest, one per area and, when the election
  generates it, a consolidated report of all areas. In an event with many
  areas, rendering and storing the reports of each area can take longer than
  the tally itself. With **Without area reports** the tally renders only the
  per-contest and per-election reports, which are the same as with **All
  reports**. Results are still computed and stored for every area, and the
  results database is complete; areas simply have no report to download.
  Each tally uses the value set when it was started.
- **Voting Portal Countdown Policy**:
  - Define the session timeout duration in seconds.
  - Configure the countdown warning and logout alert thresholds.
- **Keys/Tally Ceremonies Policy**:
  - Allow for the automatic generation of keys and tallies, eliminating the need for trustees involvement.
- **Weighted Voting Policy**:
  - **Weighted Voting for Areas**: Enable weighted voting for areas.
  - **Weighted Voting for Voters**: Give each voter their own weight, so that a
    voter with weight `w` contributes `w` votes. Add a `vote-weight` column to
    the imported voters csv holding a whole number between 1 and 4294967295
    (2^32 − 1). A voter with no column, or with a blank cell, votes with a
    weight of 1. A row whose weight is not a whole number, such as `25.50`, or
    is above the maximum, rejects the import with an error naming the row, so
    the limit is checked before voting opens. The one exception is a tally
    session created before this release, which can only count weights below
    131072; see the note on such sessions below. Decimal weights are not
    supported: scale them to whole numbers first, for example ×100. Near spellings that
    differ only in case or in `_` and `.` — `vote_weight`, `voteWeight`,
    `vote.weight` — are rejected rather than imported, because they would be
    stored under a name the tally does not read. A column named simply `weight`
    is **not** rejected: it is the name of the unrelated area weight, so it
    imports as an ordinary attribute and every voter tallies at 1. The column is
    named after the `vote-weight` voter attribute it becomes, so an exported
    voters file can be edited and re-imported unchanged. Cannot be combined with
    Delegate Voting, and every contest in the election event must use the
    Plurality at Large counting algorithm — counting a ballot more than once
    has no defined meaning for the others, so the tally refuses to run. Approved
    tally sheets are refused for the same reason: a tally sheet reports a count
    of paper ballots and has nowhere to record a weight, so its votes would be
    added to the weighted totals at a weight of one each, which decides contests
    rather than merely under-counting them. Decoded ballots cannot
    be included in the published results either, for the reason in the warning
    below. Check both before ballots are published: neither the counting
    algorithm nor a published ballot can be changed once voting has begun.
    The summed weight of an area or a contest has no limit of its own. The mix
    holds at most one ciphertext per voter per batch however large the weights
    are, and the tally counts each ballot in the batch for `2^n` as `2^n`
    ballots instead of repeating it, so the time and memory a tally needs grow
    with the number of voters, not with their weights. Every count the tally
    produces is checked against 9007199254740991 (2^53 − 1), the largest whole
    number the Admin Portal and the results website show exactly. Reaching it
    takes more than two million voters at the maximum weight, and a tally whose
    counts would pass it fails rather than publishing a rounded or wrapped
    number.

    Turnout figures under this policy mix units. The eligible-voter census and
    the count of voters who cast a ballot are headcounts, and so are the Total
    voters and Non-voters figures on the Tally screen. A contest's vote figures
    are voting power: its total, valid, blank and invalid votes, the candidate
    totals, and participation by channel. A contest's turnout, its votes as a
    percentage of the census, therefore compares voting power with a headcount,
    and is capped at 100%. Ballots with no matching voter have no weight, and
    are counted one each among the auditable ballots and in participation by
    channel.

    If any area still carries a Weight from a previous Weighted Voting for Areas
    configuration, the tally is refused until it is cleared, because the two
    weightings would multiply. **Check this before publishing ballots.**
    Selecting this policy hides the Weight column and field without clearing
    what they hold, so an area can keep a weight that nothing in the interface
    shows, and the refusal arrives only when the tally is created — after voting
    has closed, when the ballots can no longer be republished and there is no
    remedy left. Clearing it means switching back to Weighted Voting for
    Areas, which makes the Weight field visible again, clearing the Weight on
    each area, switching to Weighted Voting for Voters, and only then publishing
    the ballots.

    :::caution Set the weights before extracting ballots for a tally
    Extracting the ballots for a tally writes them to the bulletin board, which
    is append-only. If a vote weight is changed after that, or a voter who had
    voted is disabled or removed, the board no longer matches and the tally
    refuses rather than publishing a total that counts some voters at their old
    weight and their new one at once. Putting back exactly what changed clears
    it. Nothing else does: the ballots already on the board will be mixed and
    published whatever the tally counts, so weights extracted wrongly cannot be
    corrected afterwards, and a voter whose account was deleted rather than
    disabled cannot be restored at all — that area can then never be tallied.

    The refusal is not a guarantee that the weights used are the ones configured
    now. A weight raised so that it only adds batches the interrupted run had
    not yet written is applied as raised, because nothing already on the board
    contradicts it. Get the weights right before starting the tally rather than
    relying on this to catch a change.
    :::

    :::danger Voter weights are public, and results are attributable
    A voter's weight is applied by splitting it into powers of two. A contest
    area is mixed as up to 32 batches, the batch at position `n` counting each
    ballot in it `2^n` times, and a voter's ballot is placed in the batch for
    each power of two that adds up to their weight — weight 21 goes into the
    batches for 1, 4 and 16. No batch ever holds the same ballot twice, so
    nothing on the bulletin board repeats in a way that spells out a weight.

    That is not enough to keep a weight private. The board is public so that the
    mix can be verified, the same ciphertext appears in every batch its weight
    selects, and each ciphertext is linkable to the voter who cast it, so adding
    up the batches a ballot appears in recovers that voter's weight exactly.
    **A voter's weight is therefore public, and it is public who holds it.** This
    is the flip side of a property some bodies want: published weights can be
    audited against the board.

    The published per-candidate totals are sums over the weights of the voters
    who chose each candidate. Where weights differ from one another, that sum
    frequently identifies exactly who voted for whom — with distinct weights
    such as 1, 2, 4, 8 it always does. Turning off decoded ballots in the results
    does not prevent this; the totals alone are enough. Write-in answers are
    worse again, since an uncommon write-in appears with exactly the weight of
    the voter who wrote it.

    A batch holding very few ballots publishes those voters' choices when it is
    decrypted, because a mix of one hides nothing. Which batches are small
    depends on how the weights are spread, not on how large they are: 999 voters
    on weight 2 and one on weight 3 leave the batch for 1 holding a single
    ballot. Extracting the ballots logs a warning naming any batch below five.
    It does not refuse, since by then voting has closed and there is no remedy
    left.

    That warning is a floor, not a guarantee. A voter is exposed whenever the
    batches single them out at all — two batches whose voters differ by one
    person expose that person however large both batches are — and nothing
    detects that. Check the spread of weights before opening voting.

    Do not use this policy where ballot secrecy is required. It suits bodies
    that already publish how each member voted, such as some shareholder or
    delegate votes. Where secrecy matters and voters fall into a small number of
    weight classes, Weighted Voting for Areas gives weighting without this
    disclosure, because every voter in an area shares one weight.
    :::

    :::caution
    The `vote-weight` attribute must be declared in the election event realm's
    Keycloak user profile before use. Until it is, the weight column is missing
    from the voters export, the field does not appear when editing a voter, and
    editing a voter through the Admin Portal clears any weight that voter had.
    Importing weights and tallying them work regardless. Realm user profiles are
    not managed from this application, so declaring the attribute is an
    administrator step on the realm configuration: give it an `integer`
    validator with `min` 1 and `max` 4294967295. Realms declared while the
    maximum was 100000 keep that `max` until it is raised, so editing a voter
    in the Admin Portal refuses a larger weight there even though the import
    accepts it.
    :::

    :::note Tally sessions created before the limits were raised
    A tally session records how many weight batches each of its contest areas
    owns when it is created. Sessions created before this release own 17, so
    they still complete as before but cannot count a weight of 131072 or more:
    extracting the ballots of such a voter refuses with an error asking for a
    new tally session. Create the tally session after upgrading to count larger
    weights. Upgrade while no tally session is being created, so that no
    session is allocated by a mix of old and new services.
    :::
  - **Disabled Weighted Voting**: Disable weighted voting.
- **Delegate Voting Policy**:
  - Allows for voters to delegate their vote to another voter. An additional column needs to be included in the voters imported csv with the name `delegate-vote-to` with the username of the voter to delgate the vote to.
- **Tally Partial Results Policy**: when a tally recomputes its results while
  the trustees are still decrypting.
  - **Update on each run** (the default): every time the trustees post more
    decrypted batches, the tally recomputes the results, the results tables and
    the result reports from what has been decrypted so far, so the tally screen
    shows partial results as they come in. This suits most events.
  - **Only when complete**: while batches are still being decrypted, the tally
    only updates its progress and logs; the results, results tables and
    reports are computed once, when every batch is in. Use it for events with
    many areas and contests, where computing the results takes long enough
    that redoing it for each new set of batches delays the final result.
    Recounts and tie-break re-runs always recompute the results.

  Each tally uses the value set when it was created; changing the policy
  doesn't affect a tally already under way.
- **Vote notifications**: what the tenant's receiver is told about the votes of this event. **Disabled** (the default): nothing. **All ballots cast**: one notification per voter, when the voter has cast every ballot available to them in the event. **Each election**: one notification per voter and election, when the voter casts a ballot in that election; it names the election. Votes are notified of only when the tenant's vote notifications are enabled too, under [Settings > Integrations](../user-manual/settings/settings_integrations.md#vote-notifications). Set it before voting starts.
- **Vote notifications when voting again**: **First vote** (the default) or **Every vote**. With **First vote** a voter who votes again is not notified of again. With **Every vote** each later valid vote sends a notification of its own. It applies only when vote notifications are on.
