---
id: election_management_election_approvals
title: Approvals
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

An election's **Approvals** tab lists the enrollment applications of its Post:
those that carry the election's permission label. An election without a
permission label lists every application of the election event. Users see an
application only if their permission labels include its label, or if it has
none.

## Which Post an application belongs to

An application gets the permission label of its Post when it's stored, both
when the enrollment flow creates it and when applications are imported. The
Post is:

- the election that the application's `embassy` option maps to: the areas
  whose name or description equals the option, otherwise the areas whose
  description contains it, as long as they all vote in the same election. The
  Post enrollment windows use the same rule, so an application from an area
  served by another country's Post goes to that Post;
- otherwise, the only election that the application's area votes in.

It doesn't depend on how the application was decided: an application waiting
for manual review has its Post's label too.

An application that has no such Post, or whose Post has no permission label,
gets no label. It's listed in the election event's Approvals, but in no
election's.
