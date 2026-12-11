---
id: election_management_election_event_monitoring
title: Monitoring
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Monitoring dashboards

Monitoring is a set of configurable dashboards shown in an election event's
**Dashboard** tab. A dashboard is made of widgets, and every widget is built
the same way:

- it reads one governed **data source**, such as voter turnout, poll status
  or enrollment decisions;
- it runs one or more **queries** over that source, each a template of the
  source plus parameters;
- it draws with **dbt Charts** YAML, which controls how it looks.

What is counted, and how, belongs to the data source and cannot be
configured. What is shown, and how it looks, is configuration an
administrator can change in the Admin Portal. The
[monitoring configuration reference](../12-monitoring-configuration.md)
describes every field.

## Standard dashboard or monitoring

The **Dashboard** tab shows the monitoring dashboards when both of these hold:

- the event has been set up for monitoring (its Dashboard tab is in
  *configured* mode); and
- the user has the `monitoring-view` permission.

Otherwise the tab shows the
[standard dashboard](./01-election_management_election-event_dashboard.md),
exactly as before. A user without `monitoring-view` never triggers a
monitoring request. If the monitoring dashboards cannot be loaded, the
standard dashboard is shown with a warning above it.

New election events created with the Admin Portal's **Create election event** form
start with configurable dashboards enabled, using the shipped `comelec` preset.
The default documents and their preset version are stored with the event, so they
can be edited immediately and later software updates do not replace customizations.

Imports, including Architect and configuration packages, retain their previous
dashboard behavior; they are not automatically enabled. The current archive format
does not include monitoring mode or custom dashboard documents, so exporting and
importing an event does not preserve those
settings. An imported event can be enabled with the switch below. Existing events
are not migrated.

Use **Configurable dashboards** at the top of the Dashboard tab to switch modes.
Existing events keep their previous mode until an administrator changes it.
Turning the switch off preserves every saved dashboard, widget and theme. Turning
it on reuses that configuration; only an event with no configuration documents is
initialized from the default preset. Viewing a dashboard never initializes or
writes configuration. The switch is disabled without configuration permissions
or while the event is locked down.

To deliberately replace an event's configuration with another preset, use
[Reset to preset](#reset-to-preset) in the dashboard editor. This is separate from
the switch and replaces customizations. The backend action is
`monitoringResetToPreset`; normal enabling uses `monitoringSetMode`.

The platform ships two presets:

| Preset | For |
|---|---|
| `comelec` | An overview and a dashboard for each monitoring record of an overseas voting package, grouped by section. |
| `campus` | A university election: participation by faculty and role, and the day's operations. |

Switching the tab back to the standard dashboard keeps the configuration and
its history; switching again shows the same dashboards.

## Viewing a dashboard

### Header

The header has two rows:

- the name of the preset the event's dashboards came from (for example
  **COMELEC overseas voting**, marked **Dashboard preset**), with **Export**,
  to export the dashboard's data, **Helpdesk issues**, for users who may
  record [helpdesk issues](#helpdesk-issues), and **Edit dashboard**, for
  users who may configure monitoring;
- the **Dashboard** menu, to switch to another dashboard of the event, each
  listed under the heading of its section, then the
  [dashboard selectors](#dashboard-selectors), and on the right **Updated**
  with a time: when the figures on screen were counted (see
  [Freshness](#freshness)) and how often the dashboard checks for new ones.
  The **↻** button checks at once.

Below the header come the dashboard's section, its title and a line saying
what it shows, then its widgets. Under the widgets a footer repeats what the
figures are of (for example "All regions · Dubai PCG · All countries"), when
they were counted, and the requirement IDs the dashboard answers, if any.

The `comelec` preset has an **Overview** and a dashboard for each monitoring
record, listed under the section of the election it belongs to, in the order
an election runs: Enrollment, Test voting, Final testing and lockdown,
Voting, Voter turnout, Counting and transmission, Enrollment and voting
rates, Access and security, and Helpdesk. A record's dashboard opens on the
figure it asks for; for example, **Voted vs pre-enrolled** opens Turnout by
group on "Voted of pre-enrolled".

### Dashboard selectors

A dashboard can offer up to three selectors that apply to every widget on it:

| Selector | Chooses | "All" option |
|---|---|---|
| **Region** | A region of the event. | All regions |
| **Post** | An election of the event. | All Posts, or All authorized Posts for a restricted user |
| **Country** | The voters' country. | All countries |

A preset may give them other names (the `campus` preset calls them Campus,
Polling station and Nationality); what they do stays the same. Choosing a
Post narrows the view to that election, so the Region selector no longer
applies. A country can be combined with a region or with a Post.

Each widget follows some or all of the dashboard selectors. A widget that
does not follow a selector, or whose data source cannot be narrowed by it,
keeps showing its own scope. For example, sign-in figures have no country,
and attack detections always cover the whole event.

On an election's own Dashboard tab the Post is fixed to that election and
only Country remains. See
[election monitoring](../03-election/02-election_management_election_monitoring.md).

### Widgets

Widgets sit on a grid 12 columns wide. Each takes 1 to 12 columns; widgets
fill a row and wrap to the next, and on a narrow screen they stack. A widget
card shows:

- its title and, if it has one, a line saying what its figures are taken
  of, such as "Percentages use pre-enrolled OVs.";
- its own **widget selectors**, if it has any: a dropdown or a toggle, such
  as Breakdown (Sex, Age, Status abroad), Show (which ratio), or Resolution
  (Hour, Day). Some selectors appear only while another has a given
  value; for example, the Day picker shows only when Resolution is Hour;
- the chart;
- a **⋯** menu with **Configure widget**, **View data**, **Export** and
  **Duplicate**. Configure widget and Duplicate appear only for users who may
  configure monitoring.

A dashboard can open the same widget with different selector values; for
example, the Overview opens Voting activity by day and Enrollment and voting
rates opens it by hour. The values a viewer picks are kept while they stay in
the browser tab.

### How figures are counted

**Voting credentials** are counted, until the platform records when
credentials are issued, as issued when the voter's password is set. The
widget says so under its chart. Approved voters are those whose latest
application was accepted, and those imported without an application.

**Sign-ins** are attempts, not people. Failed attempts are shown in total
and by kind: a valid user whose authentication failed, or a username that
names no account. Forgot-password requests (a new password sent) are shown
beside the passwords reset.

**Attack detections** are counted from the same sign-in events by Step's
own rules, until an attack detection feed is connected. A detection is one
of:

- **Brute force**: an account Keycloak locks after repeated failed
  sign-ins. The realm's brute-force protection settings decide when that
  happens.
- **Credential stuffing**: a quarter hour in which sign-ins fail at least 20
  times for usernames that match no account.
- **OTP abuse**: a quarter hour in which at least 20 password resets are
  requested, each a code or a new password sent by message.

The quarter hours are those of UTC. Both thresholds default to 20; the
event's
[monitoring settings](../12-monitoring-configuration.md#attack-detection-thresholds)
can set others. The widget says under its chart "Interim figures:
detections are counted from sign-in events by Step's own rules until an
attack detection feed is connected." When the settings name who delivers
the feed, the notice names them. Detections cover the whole event, so the
Region, Post and Country selectors do not narrow them. A user limited to
some Posts sees the detections from the sign-ins they could see in Access
and security: attempts naming no account, and those of accounts whose area
votes in their Posts. A wrong one-time code and a wrong password are both
failed sign-ins and look alike here; both count towards Keycloak's
lockouts.

**Helpdesk** figures are the [issues recorded in Step](#helpdesk-issues),
until a helpdesk system is connected. The widgets say so under their
charts: "Interim figures: issues recorded in Step until a helpdesk system
is connected." **Issues** counts every issue in scope, and **Pending
issues** those not resolved yet. An issue logged without a Post counts for
the whole event only, and only for users who see every Post.

The counting rules belong to the data sources and are the same on every
dashboard:

- **Voters are counted once per scope.** A region's voters are counted over
  the region, never added up from its Posts, so a voter who can vote in two
  Posts is still one voter of the region.
- **Ratios are a numerator over a denominator**, both counted at the same
  scope. Where the denominator is zero the ratio shows as **—**, not 0%.
- **"Voted of pre-enrolled" counts only pre-enrolled voters.** Its numerator
  is the pre-enrolled voters who voted, so voters who vote without
  pre-enrolling count in **Voted** but never push it past 100%.
- **Missing values are shown.** A voter with no recorded sex, age or country
  appears in an **Unknown** group (or the preset's word for it), always last
  and never dropped by a row limit.
- **Turnout counts each voter's first valid vote.** Revotes do not count
  again, and activity charts place each voter in the hour or day of their
  first vote.
- **Hourly and daily buckets** are in the event's time zone, each from its
  start up to, but not including, its end, so they add up to the totals.
- **Sign-in figures are attempts, not people.** Two failed sign-ins by one
  voter count twice. Attempts with a username that matches no voter belong to
  no Post, so they are counted for the whole event only, and the widget says
  so.
- **Milestones count Posts.** "Posts opened" is out of the Posts in scope.

Charts show rounded numbers (such as 647 K); KPIs show exact counts and
percentages to one decimal (874,624 and 53.2%). **View data** shows the exact
values behind a chart.

### Freshness

Figures come from a snapshot, not from a live query. A background job counts
every configured event at a fixed interval, 30 seconds unless the deployment
sets another, and stores a new snapshot only when something changed. Every widget on the screen shows the same snapshot,
and the header's **Updated** time says when it was counted, in the event's
time zone. Before the first count finishes, the header shows **Not counted
yet**.

The dashboard checks for a new snapshot at the same interval while its
browser tab is visible (the header shows it, for example **every 30 s**), and redraws a widget only when its figures changed. The
number of people watching a dashboard does not change how often the data is
read.

### Widget states

A widget that cannot show a chart says why:

| Message | Meaning |
|---|---|
| **Not connected** · reason. Nothing is shown until it is. | The data source's producer is not available yet. The widget never shows zero in its place. |
| **Not counted yet** | No snapshot exists yet. The widget updates on its own. |
| **Counting this selection** | This combination of allowed elections has not been counted yet; it is counted in the next pass, within about a minute. |
| **The chart could not be drawn** | The chart engine failed or took too long. The figures are shown as a table instead. |
| **This widget cannot be shown** | Its configuration has a problem. |
| **This widget could not be loaded** | The request failed. It is tried again when the dashboard updates. |

Every data source the platform ships is counted now, so no widget of the
shipped presets shows **Not connected**. It would show only for a data
source declared before what feeds it exists, and its widget would then show
no figure, not even zero.

**Test voting** counts the pre-enrolled voters who cast a ballot in an ERT
test election, under the Post the test election copies. Those test ballots
never count as votes in **Voter turnout** or the activity widgets.

**Final testing and lockdown** shows each Post as **Not tested**, **Tested**
once its final testing window has closed, or **Locked down** once tested
while the event is locked down.

### View data

**View data** in a widget's ⋯ menu opens a table of the rows the widget's
query returned, with exact values, for the snapshot and selections on
screen.

### Export

**Export** in the header exports the dashboard's data; **Export** in a
widget's menu exports only that widget, in CSV unless you choose SQL. The **Export monitoring data** dialog
asks for:

- the format, **CSV** or **SQL** (`CREATE TABLE` and `INSERT` statements);
- a **From** and **To** time. Times are in the event's time zone. Hourly and
  daily activity is exported from the start time up to, but not including,
  the end time; status and totals as recorded at each hour in the range.

The export uses the snapshot the dashboard shows, with its selectors, and the
widgets as they were when that snapshot was recorded: a widget saved since
shows on the dashboard at once, and in exports from the next snapshot. It
runs as a task (Export Monitoring Data in the **Tasks** tab), and the file
downloads when it is ready. A snapshot stays available for export for two
hours after a newer one replaces it; after that, refresh the dashboard and
export again.

Every widget and query of the export is in the file. A query with nothing to
show has one row with its name and no figures, with the notice
`NO_ROWS_IN_RANGE` (activity with no hour in the range) or `NO_ROWS`; a widget
whose data source is not connected has one row with `NOT_CONNECTED`.

### What a restricted user sees

Permission labels limit monitoring the same way they limit the rest of the
Admin Portal. A user whose roles carry labels sees only the elections those
labels allow, and the elections that have no label:

- the Post selector lists only those elections, under **All authorized
  Posts**;
- the Region and Country selectors list only what those elections contain;
- every figure, including the "All" totals, is counted over those elections
  only, so it can differ from what an unrestricted user sees;
- asking for a Post, region or country outside them is refused.

The first time a combination of allowed elections is viewed, its widgets
show **Counting this selection** until the next pass has counted it.

## Helpdesk issues

Until a helpdesk system is connected, the Helpdesk figures count the issues
recorded in Step. Users with the `monitoring-helpdesk-write` permission
record them: **Helpdesk issues** in the dashboard header opens the event's
issue log, where they can:

- list the issues, newest first, showing **All**, **Pending** or
  **Resolved**;
- log an issue;
- mark an issue **In progress** or **Resolved**, or reopen a resolved one.

An issue has:

- a **Post**, the election it is about. It is optional: an issue without a
  Post is the whole event's;
- a **region**, also optional. Choosing a Post fills in its region. Left
  empty, the issue counts in its Post's region;
- a **category**, in free text of up to 100 characters. Charts by category
  show it as written, so use the same words for the same kind of issue;
- a **status**. A new issue is open unless another status is chosen, such
  as **Resolved** for one already solved;
- a **reference**, optional: the issue's number in another helpdesk system.
  A reference belongs to one issue of the event. A helpdesk system can
  record its tickets in the same log, each under its own reference.

Users limited to some Posts see and change only their Posts' issues. An
issue without a Post counts for the whole event only, and only users who
see every Post can see, log or change it. On an election's own Dashboard
tab the log holds that election's issues only, and new issues are logged
for it.

An issue is pending until it is resolved, and again once reopened. The
dashboards count a change at the next snapshot pass (see
[Freshness](#freshness)), so the figures follow within one interval, not at
once. Every change is recorded in the event's
[Logs](./11-election_management_election-event_logs.md) under the name of
the user who made it.

## Configuring dashboards

Users who may configure monitoring see **Edit dashboard** in the header and
**Configure widget** and **Duplicate** in each widget's menu. Configuring
needs all of:

- the `monitoring-configure` permission;
- the `election-event-write` permission;
- an election event that is not locked down. Once the event's **Lockdown
  Status** is enabled, its monitoring configuration can no longer change.

### How a change is saved

Dashboards, widgets and themes are stored per event as YAML documents. Every
save is checked on the server before it takes effect:

1. against the platform's policy: no SQL, URLs, links, markup or typed-in
   data, and only what the data source offers;
2. against the rest of the event's configuration: a dashboard names widgets
   that exist, a group-by names a configured dimension;
3. by the chart engine: the dbt Charts schema, and a test render with sample
   figures.

If any check fails, nothing is saved, the problems are listed by where they
are in the YAML, and the previous revision stays live. Warnings (for example
a dashboard selector that narrows none of its widgets) do not block a save.

Each accepted save becomes a new **revision** of the document, with its
author and time, and is recorded in the event's electoral log (see the
[Logs](./11-election_management_election-event_logs.md) tab). Earlier
revisions are kept.

If someone else saved the same document while you were editing, the save is
refused and **Someone saved first** opens, naming who saved which revision.
Choose **Reload** to start again from their revision, **Copy my YAML** to
keep your text on the clipboard, or **Keep editing**. If the server is busy
with other changes to the same event, or the chart engine cannot be reached,
nothing is saved and the save can be tried again.

### Configure widget

**Configure widget** opens the widget's definition next to a live preview.
The first three tabs edit the same YAML:

- **Data & query**: title, data source, query template, measures,
  numerator and denominator, group by, sort and row limit, and which dashboard
  selectors the widget follows. **Query result · first rows** shows what the
  query returns. The help under the data source states its counting unit,
  for example "Counts distinct voters; counting rules are fixed by the data
  source."
- **Selectors**: each widget selector's label, control (dropdown or toggle),
  options and default. Selectors appear in the widget header; their values
  feed the query.
- **YAML**: the whole definition, including the dbt Charts `chart` block.
- **Preview**: the draft alone, across the dialog's full width and at the
  widget's own height, with its checks underneath. Beside the other tabs the
  preview is drawn at the width of the widget's card.

While the YAML has a syntax error, the form tabs are read-only; fix it in
the YAML tab to use them again. Problems are listed under **Checks**, each
marked as a YAML syntax error, a browser check or a server check.

The footer shows the preview's state: the scope it was drawn for, **Valid**
or the number of errors, chart warnings, how long the render took, and the
revision being edited with who saved it and when. **Validate** runs the
server's checks without saving; **Save widget** saves. A widget can appear on
several dashboards, and a saved change shows on all of them.

### Edit dashboard

**Edit dashboard** turns the dashboard into an editor where you can:

- change its **Title**;
- choose its **Dashboard selectors** (Region, Post, Country);
- choose its **Theme**, and open the theme editor;
- set each widget's **Width**, shown as "6 of 12";
- reorder widgets with **Move up**, **Move down** or by dragging;
- **Remove** a widget from the dashboard; the widget itself stays in the
  catalog;
- **Duplicate** a widget, which adds a copy under a new id that can be
  changed without affecting the original;
- **Add widget** from the catalog, which lists every widget of the event
  grouped by data source and can be searched by title, data source or
  requirement ID.

**Save dashboard** saves it as a new revision; **Cancel** discards the
changes. While editing, the dashboard does not refresh.

Per-dashboard selector defaults (the `values` of a layout entry) and the
dashboard's requirement IDs are part of its YAML; see the
[configuration reference](../12-monitoring-configuration.md#dashboard).

### Theme editor

**Dashboard theme** shows the theme's YAML next to real widgets drawn with
it, and says how many widgets it applies to. A theme holds the dbt Charts
style (base theme, fonts, palette, category colours) merged into every
widget on the dashboards that use it; a widget's own style wins over the
theme's. **Apply theme** saves it. The `default` theme cannot be removed,
because widgets shown outside a dashboard use it.

### Reset to preset

**Reset to preset** replaces every dashboard, widget and theme of the event,
and its settings, with the chosen preset's. The current configuration stays
in the history. The event's **settings** (time zone, where region and country
are read, who counts as pre-enrolled, the voter dimensions, the attack
detection thresholds) can only be changed this way, because they decide who
and what is counted.

## Permissions

| Permission | Allows |
|---|---|
| `admin-dashboard-view` | The event's Dashboard tab, standard or monitoring. |
| `monitoring-view` | See the monitoring dashboards, view a widget's data and export it. |
| `monitoring-configure` | Edit widgets, dashboards and themes, and reset the event to a preset. Also needs `election-event-write`. |
| `monitoring-helpdesk-write` | Record helpdesk issues and change their status, from **Helpdesk issues** in the header. |

See [Permissions](../user-manual/users-and-roles/users-and-roles_permissions.md#monitoring-dashboard-permissions)
for which roles receive them.
