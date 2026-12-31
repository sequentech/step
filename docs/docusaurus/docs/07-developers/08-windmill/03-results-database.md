---
id: windmill_results_database
title: Results Database
sidebar_position: 3
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Results Database

Every tally saves its results in an SQLite file, `results.db`. The results page of the Admin
Portal, the publication of results and the spreadsheet export read this file.

## Tables

| Name | Content |
| --- | --- |
| `election_event`, `election`, `contest`, `candidate`, `area`, `area_contest` | The configuration of the election event at the time of the tally |
| `results_event` | One row, with the identifiers and the documents of the tally's results |
| `results_election` | The totals of each election |
| `results_contest`, `results_contest_candidate` | The results of each contest and of its candidates |
| `results_area_contest`, `results_area_contest_candidate` | The same results for each area |
| `results_election_area` | The documents and the blank ballots of each area of an election |
| `ballot` | The decoded ballots, only if the election event includes them |

## Compact layout

An election event can have tens of thousands of areas, and then almost all the rows are results by
area. Each of those rows has up to eight identifiers of 36 characters, which would take most of the
file. For this reason, four of the names above are views, and their data is in other tables where
each identifier is stored only once:

| View | Stored in |
| --- | --- |
| `area` | `stored_area` |
| `results_area_contest` | `stored_area_contest` |
| `results_area_contest_candidate` | `stored_area_contest_candidate` |
| `results_election_area` | `stored_election_area` |

- `stored_id` has every identifier with a number. The other `stored_` tables have the number of each
  identifier, in columns like `contest_number` and `area_number`.
- The metrics of a contest, which are JSON in the column `annotations`, are stored as numbers in
  columns like `metric_over_votes`. The view builds the same JSON from them.
- Columns without any value, and columns with the same value in the whole file, aren't stored. The
  views have them too.

The views have the same columns and values as the tables that they replace, except for two things:

- The `id` of a row of results is made of its numbers, like `12-345`. The `id` of an area is its real
  identifier.
- `created_at` and `last_updated_at` are empty.

## Reading the file

- Read the views, not the `stored_` tables, which can change in any version.
- Files of earlier tallies have tables with the names of the four views. The same queries work on
  both.
- When you list the tables of a file, include the views and leave out the `stored_` tables:

  ```sql
  SELECT name FROM sqlite_master
  WHERE type IN ('table', 'view') AND name NOT GLOB 'stored_*'
  ORDER BY name;
  ```

- The results by area are sorted by contest and then by the name of the area. The candidates of a
  contest have the same order in all its areas. Use `ORDER BY` for any other order.
- Queries that filter by `contest_id` are fast, because the rows of a contest are together.

## How the file is written

1. Velvet's `generate_db` pipe writes the results in plain tables, and Windmill adds the documents.
2. Before the upload, Windmill rewrites a copy of the file in the compact layout, in
   `packages/windmill/src/services/compact_results.rs`.
3. It compares every row of the views with the original one, and then replaces the file with the
   copy. If any row is different, or if the step fails, the file stays as it was, with the plain
   tables, and Windmill logs `The results database could not be compacted`.

The file that the results website downloads for the whole election event is made from this one, with
only the columns that can be public, and it's rewritten in the same way.

A new column in the four tables needs no change in the compact layout: it's stored as it is.

:::warning

Windmill versions without the compact layout only look for tables. They publish a compact file
without its results by area, and without an error. Don't publish results during the update to the
first version that has it, or after going back to an earlier one.

:::
