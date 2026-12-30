---
id: results_website
title: Results Website
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Results Website

The results website publishes a deliberately reduced, read-only view of a completed tally. Publication creates a new version; it never modifies the tally database or exposes ballots, document references, internal statistics, or data from unselected events, elections, contests, or areas.

## Policy and permissions

Configure the policy in the election event data screen using its dedicated **Save** action. Saving the rest of the election event does not change this policy.

- `Disabled` removes the event from discovery and cleans up active publication artifacts.
- `Enabled` permits publication using the configured access and visibility values.
- `Public` access supports only `Full event` visibility.
- `Authenticated` access supports `Full event` or `Area based` visibility. Area-based voters receive only the artifact for the area in their event-realm token.

`publish-results-write` is required to configure the policy, publish, revoke, or rebuild discovery. `publish-results-read` is required to read publication history. The generic `admin-user` role cannot read history or change `presentation.results_website` directly.

## Layout

The `layout` of the policy sets how visitors reach the results:

- `by_contest`, the default: they pick an election, one of its contests and one of its areas. The browser downloads the results of every area at once.
- `by_area`: they choose or search for their area and see the results of its contests, for the area or for the whole contest. The browser only downloads the areas to choose from and the results of the chosen one, so the website stays light with tens of thousands of areas and many visitors.

The data screen doesn't show the layout, but it keeps it when the policy is saved. Set it in the election event's configuration before importing it. Like the rest of the policy, it is part of a JSON text in `presentation.results_website`:

```json
"results_website": "{\"status\":\"enabled\",\"access\":\"public\",\"visibility_scope\":\"full_event\",\"layout\":\"by_area\"}"
```

With the `by_area` layout:

- Access has to be `Public`. An `Authenticated` website always has the default layout.
- So does the website of an event with weighted voting, or with a preferential contest, whose votes are counted in rounds over all the areas together.
- An area that contains others shows its own votes and theirs added up. Its contests are the ones linked to it or to an area that contains it.
- Each area is shown by its description or, without one, by its name. The start that it repeats from an area that contains it is left out: `Region 1 · District 2` is listed as `District 2` inside `Region 1`.
- Visitors can search all the areas at once when there are up to 2,000. With more, they first choose one of the areas at the top, if those are up to 2,000, and then search inside it. An area that contains all the others is not listed, since its results are those of the whole event.
- The address of the page includes the chosen area, so it can be shared.

The lists of areas are labelled `Area`. Name them after what they contain, such as regions and districts, with the Results Portal [text overrides](./02-reference/02-election-event/04-election_management_election-event_localization.md) `resultsPortal.areaLookup.level1` for the areas that no other contains, `resultsPortal.areaLookup.level2` for those directly inside them, and so on. The other texts of the page can be changed in the same way.

This layout can also leave a figure out of the page and of the files that visitors download. Give its text an empty override, `""`, in every language of the event. The Localization screen doesn't take an empty text, so set it in the election event's configuration, under `presentation.i18n`:

- `resultsPortal:resultsPortal.summary.participation`, the turnout, which is only on the page;
- `resultsPortal:resultsPortal.summary.eligibleVoters`, the eligible voters;
- `resultsPortal:resultsPortal.resultsAndParticipation.blankVotes` and `resultsPortal:resultsPortal.resultsAndParticipation.invalidVotes`, the blank and the invalid votes of a contest.

This only changes what is shown. The figures are still in the published files that the page reads.

### Filter by type of contest

With the `by_area` layout, visitors can also filter the results by type of contest, such as governors or mayors:

1. Give each contest an annotation with its type, for example `"office": "mayor"`.
2. Set `contest_type_annotation` in the policy to the key of that annotation:

   ```json
   "results_website": "{\"status\":\"enabled\",\"access\":\"public\",\"visibility_scope\":\"full_event\",\"layout\":\"by_area\",\"contest_type_annotation\":\"office\"}"
   ```

3. Name each type with the text override `resultsPortal.areaLookup.contestType.` followed by the type, such as `resultsPortal.areaLookup.contestType.mayor`. A type without one is shown as it is in the annotation.

The page then has a button for each type, in the order of the contests, when there are at least two. Choosing one leaves out the contests of other types, and the areas to choose from first that don't have any of that type. Contests without the annotation are only shown under `All contests`.

Until visitors choose a type, the page shows the contests of all of them. To show contests only once a type is chosen, also set `contest_type_filter` in the policy to `required` instead of the default, `optional`. The page then has no `All contests` button, and asks visitors to choose a type with the text `resultsPortal.areaLookup.chooseContestType`. Nobody could see a contest without the annotation that way, so the filter stays `optional` if any of the published contests lacks it.

The type of a contest is the one it had when the tally ran. The other annotations are not published.

### Download the results

With the `by_area` layout, visitors can save the results as a CSV or a TXT file, which has tabs instead of commas. Both open in a spreadsheet and have a row for each candidate, with their votes and the totals of the contest:

- Before they choose an area, the file has the whole results of every contest.
- With an area chosen, it has the results in each of the areas inside it that contain no others. An area that does contain others has rows of its own only when some voters belong directly to it. Each vote is in a single row, so the rows can be added up.
- With `The whole contest` chosen, it has the whole results of the contests on the page.

The file only has the chosen election and type of contest, or every type when none is chosen. Its columns are named after the texts of the page and those that start with `resultsPortal.download.`, which can also be overridden: `resultsPortal.download.fileName` is the start of the file's name, and the rest is what the visitor chose. The files of different areas have the same columns, so they can be put together.

The browser prepares the file when a visitor asks for it. The website stays as light for everyone else.

## Last level of areas to publish

By default, the results of every area are published. To stop at a level, for example so that nobody can see the results of a single polling station, set `last_area_level` in the policy. It is a whole number from 1: level 1 is the areas that no other contains, level 2 those directly inside them, and so on. With regions, districts, towns and polling stations, this publishes the results down to the towns:

```json
"results_website": "{\"status\":\"enabled\",\"access\":\"public\",\"visibility_scope\":\"full_event\",\"last_area_level\":3}"
```

Like the layout, it isn't shown in the data screen, which keeps it when the policy is saved. It works with both layouts, and with public and authenticated access:

- The votes in the areas below that level are added to those of the area at that level that contains them. Nothing published says that those areas exist: neither the database that the browser downloads nor the lists, the search and the downloads of the `by_area` layout have their names or their results.
- The whole results of each contest don't change.
- The votes of a preferential contest are counted in rounds, so the results of several areas can't be added up. In an area where that would be needed, the contest is left out. Its whole results are still published.
- Area-based voters whose area is below that level receive the results of the area at that level that contains theirs.
- An area at that level with a single area inside it has the same results as the one inside. If those can't be public, stop at a higher level.

The Admin Portal still shows the results of every area.

Set it before publishing the results. If they are already published, publish them again after the change: the files of the earlier version are deleted, but browsers and a CDN may keep them for up to a day. A policy with any other value can't be read, so the results aren't published until it is corrected.

## Publishing and routes

After a tally completes, select the contests and publish from the tally screen. Event publications are available at `/:electionEventId`; election-specific publications are available at `/:electionEventId/elections/:electionId`. An election route may use an event publication only when that publication explicitly contains the requested election.

Each route has monotonically increasing versions. A successful replacement supersedes the prior version and deletes its public or private artifacts. Mutable discovery indexes and latest aliases use `no-store`; immutable versioned artifacts may be cached. A `by_area` page that is already open switches to the new version the first time it needs a deleted file.

Empty tallies still render General Information and Participation Summary pie charts as 100% non-voters. Candidate, blank, explicit/implicit blank, invalid, and preferential results retain their typed tally meaning.

## Revocation and audit

Revocation records `Revoked` and `revoked_at` before cleanup, so retrying the same action safely resumes cleanup after an object-store failure. Revocation removes the publication from discovery and deletes its public or private backing objects and document rows. Publication history shows the revocation time.

Browsers and a CDN may keep files of a revoked `by_area` website for up to a day. Purge them from the CDN after revoking it.

Publish and revoke actions are written to the electoral log with the publication id, action, route, access, visibility, contest ids, and acting user. If discovery becomes stale after an infrastructure failure, use the results-publication refresh action; retry a revoked publication's revoke action to resume artifact cleanup.

## Branding and custom CSS

The results website has the branding of the event's Voting Portal: its logo, browser tab icon and title, platform branding policy, and custom CSS. It uses those the event has when the results are published, so publish them again after a change.

The published manifest captures `presentation.css` from the election event and each selected election. The elections' CSS is the one they had when the tally ran. Event CSS loads first; the current election CSS loads second and therefore can override it. This works on both event and election routes and when the selected election changes.

Stable selectors use the `seq-results-` prefix. Important examples include:

- `.seq-results-page`, `.seq-results-page__header`, `.seq-results-summary`, `.seq-results-selector`, and `.seq-results-contest`;
- BEM-style elements such as `.seq-results-summary__pie`, `.seq-results-contest__title`, and `.seq-results-selector__selected-result`;
- in the `by_area` layout, `.seq-results-page--by-area`, `.seq-results-choices`, `.seq-results-lookup`, `.seq-results-area`, `.seq-results-download`, `.seq-results-figure`, and `.seq-results-candidate`;
- fixed state classes such as `.seq-results-access--public`, `.seq-results-visibility--area_based`, and `.seq-results-contest--preferential`;
- entity classes such as `.seq-results-event--<id>`, `.seq-results-election--<id>`, `.seq-results-contest--<id>`, `.seq-results-area--<id>`, and entity-specific row/tab classes.

Entity values are reproducibly normalized by replacing characters outside letters, digits, `_`, and `-` with `-`; a missing area uses `global`. Prefer semantic classes for layout and entity classes for election-specific branding.

To change the colours of a pie, set the `fill` of its slices, which are numbered in the order of its legend: `.apexcharts-pie-slice-0`, `.apexcharts-pie-slice-1`, and so on. The legend and the percentages follow the slices.

## Deployment configuration

`RESULTS_PORTAL_URL` must be configured before application deployment so event creation/import can create the dedicated `results-portal` Keycloak client with only the results-site redirect pattern. The results portal uses `RESULTS_PORTAL_CLIENT_ID=results-portal`. `DISABLE_AUTH` is development-only and must not be enabled in deployed environments.

The portal reads the published files from `PUBLIC_BUCKET_URL`. Browsers request the discovery file and the manifest on every visit. They keep the files of the `by_area` layout, which never change once published, for a day. When many visitors are expected, serve the bucket through a CDN, which can keep those files too.
