---
id: election_management_election_event_approvals
title: Approvals
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

The **Approvals** tab of an election event lists the enrollments of its voters. Each enrollment is
compared with the voter registry when the voter enrolls, and is then:

- **Approved**: the voter is enrolled without anybody reviewing the enrollment.
- **Needs review**: an election officer reviews the enrollment and approves or rejects it.
- **Rejected**: the voter is told why and is not enrolled.

Which of the three happens is decided by the election event's **approval matrix**.

## The queue

The first time you open the tab in a browser, it shows the enrollments that need review. After
that, it opens with the filters you last used for this election event (or election) in this
browser: status, search, any added filters, sorting, page size and page. A filter you removed stays
removed: after removing **Status**, the tab keeps showing every enrollment.

- Each administrator who signs in on the same browser keeps their own filters. Another browser
  starts again from the enrollments that need review.
- Nothing is stored on the server. The filters, including any search text or voter details typed
  into them, stay in this browser's storage until its site data is cleared, also after signing out.
- Saved filters that no longer apply, for example one on a voter attribute that was removed, are
  discarded and the tab opens as on a first visit. An administrator without permission to read
  voter attributes always starts from the enrollments that need review, because their saved filters
  can't be checked.
- The tab always shows the enrollments of the election event (or election) you are on, whatever was
  saved.
- A saved search for a support reference is looked up again when the tab opens; the enrollments it
  matched before are not reused.

Each row shows:

| Column | What it shows |
|---|---|
| Voter | The name and email on the enrollment, and the support reference the voter was given |
| What happened | Which details differ from the registry, or that the voter typed their details by hand; for a decided enrollment, who decided it |
| Post | The area of the enrollment, or the Post the voter named |
| When | How long the enrollment has been waiting, and the day it was sent |
| Status | Needs review, Approved or Rejected |

- **Search** finds enrollments by any text the voter gave (name, email or ID number) or by the
  support reference the voter was given.
- **Status** switches between the enrollments that need review and those already approved or
  rejected. **Add filter** filters by verification, IDs or any voter attribute.
- **Columns** shows more columns (verification, verified by, IDs and every voter attribute) and
  changes their order.
- The menu at the end of a row opens the enrollment or, with **See the rule that decided**, the
  approval matrix simulating that enrollment.

**Import** and **Export** work on the enrollments as CSV files.

## Review an enrollment

Select a row to review the enrollment. The top of the page says why it needs a person, for example
that the first name is "Juan Carlos" on the enrollment and "Juan" in the registry, and names the
matrix version and rule that sent it to review. **See the rule** opens the approval matrix
simulating this enrollment (see [Simulate an enrollment](#simulate-an-enrollment)).

The review has three steps:

1. **Check the identity.** Shows how the voter's identity was established and the details on the
   enrollment. When the voter typed their details by hand instead of scanning an ID, meet them in
   person or by video call, compare their ID with the details, and tick the confirmation. The
   enrollment can't be approved before that.
2. **Find the voter.** Lists the registry voters closest to the enrollment, the best match first,
   with how many of the compared details match. A voter who is already enrolled can't be chosen.
   Choosing a voter compares each detail on the enrollment with the registry. If the voter is not
   listed, search the registry by name or email, or choose **None of these is the voter**.
3. **Decide.** **Approve** links the enrollment to the chosen voter, after a confirmation; the
   voter is told and can sign in to vote when voting opens. **Reject** asks for the reason (missing
   data, no matching voter, already approved, or other with your own message) and shows the message
   the voter will get. Neither can be undone.

An approved enrollment opens with how it was decided and its details, and names the voter it
enrolled: select the voter to open the **Voters** tab filtered to them. A rejected enrollment can
still be approved with the same steps.

The page shows the enrollment's support reference, the code the voter is given when their
enrollment needs review. Each step of an enrollment's approval (the request, its signatures, the
completed approval and its result) is in the election event's **Logs** with the enrollment's ID and
support reference, and in the voter's **User's Logs**.

The registry comparison on this page ignores capital letters, accents and hyphens in the same way
the rules do, and compares first and middle name together for a driver's license, a seafarer's
book and a passport read by the scanner. A passport that doesn't give the middle name is matched
by the first name alone.

## Approval matrix

Select **Approval matrix** in the toolbar of the Approvals tab to see the matrix in force. The page
shows its version and who saved it, and has three parts.

### What we compare

The voter details that are compared with the registry voter, for example first name, middle name,
last name, date of birth and embassy. Names ignore capital letters, accents and hyphens. For a
driver's license and a seafarer's book, first and middle name are compared together: the first name
carries the result and the middle name has none of its own. So are those of a passport read by the
scanner, which reads the single given names field of its machine-readable zone. A Philippine
passport prints the middle name only above that zone, so the scanner doesn't read it; other
passports write every given name there. The given names of a passport therefore match the registry
voter's first name, alone or joined with the middle name: `JUAN CARLOS` and `JUAN CARLOS SANTOS`
both match the voter Juan Carlos, middle name Santos, and `JUAN CARLOS REYES` doesn't. Two registry
voters who differ only in the middle name both match such a passport, and the enrollment goes to a
person. A passport enrollment with a middle name of its own, typed apart, compares the two apart.
Approving a passport enrollment never changes the voter's first and middle names: the voter keeps
the registry's middle name, which the voter's details, this review and the reports show.

Select a detail to stop or start comparing it, and **Compare another detail** to add any other
voter attribute. Conditions on a detail that is no longer compared are removed from the rules.

### Rules

Rules are checked from the top and the first rule that fits decides the enrollment. When none
fits, the last rule, **Otherwise**, applies. Each rule reads as a sentence: **When** its conditions
hold, **Then** its decision, with what the voter is told.

A rule can have any of these conditions; a condition that doesn't matter is left out:

| Condition | Values |
|---|---|
| Identity check | Verified by ID scan, or typed by hand |
| Voter in the registry | Yes or no |
| Already enrolled | Yes or no |
| ID type | The type of identity document presented |
| Details that differ | None, exactly 1, at most 1, exactly 2, at most 2, 3 or more |
| Each compared detail | Same or different |

A voter is already enrolled when they have an approved enrollment in the election event, or
when an enrollment verified their identity (`sequent.read-only.id-card-number-validated` is set).
An email or mobile number on the voter doesn't make them enrolled: an election manager can type
those on a voter who never enrolled.

A rule decides one of:

| Decision | Result | What the voter is told |
|---|---|---|
| Approve automatically | Approved | Nothing |
| Send to a person | Needs review | Required |
| Reject | Rejected | Required |

What the voter is told is one of: No matching voter, Already approved, Missing data, Identity not
verified, Details differ and Other. The rule editor shows the message the voter sees for each.
Details differ is only for rules that send the enrollment to a person, and is meant for a voter
found with some details that differ: the voter is told that an election officer will review the
enrollment, and the last enrollment page and the pending email and SMS list the details that
differ.

An enrollment the rules approve is still rejected, as Email used by another voter, when another
voter of the election event already has its email: each email can belong to one voter only. The
voter is told to enroll again with a different email.

When the registry returns several voters for an enrollment, each one is checked against the rules,
and the results are combined always in the same way, whatever the order of the voters:

1. Exactly one voter approved: the enrollment is approved for that voter.
2. Several voters approved: the enrollment goes to a person.
3. Otherwise, any voter sent to a person: the enrollment goes to a person.
4. Otherwise the enrollment is rejected. If one of the voters is already enrolled, that is the
   reason.

When the registry returns no voter, only the rules that compare no details can apply, and then
Otherwise.

### What a matrix can never do

These limits are part of the platform. A matrix that breaks one can't be saved, and enrollment
applies them again when it decides:

- An enrollment whose identity was typed by hand is never approved automatically.
- A voter who is already enrolled is never approved again.
- Nobody is approved without a voter in the registry.
- The last rule can send enrollments to a person or reject them, not approve them.
- Every decision other than approving says what the voter is told.

The rule editor also refuses a rule without conditions, because it would decide every enrollment
that reaches it and hide the rules below.

### Simulate an enrollment

The panel beside the rules decides one enrollment with the rules on the screen, including changes
that are not saved yet, exactly as a real enrollment with the same details would be decided (how
the identity was checked, whether the voter is in the registry and already enrolled, the ID type,
and which details are the same). It never changes an enrollment and saves nothing. What the panel
is about depends on where the matrix was opened from.

**From the toolbar**, the panel is **Try an example**. It starts with the **sample enrollment**:
a verified voter in the registry, not enrolled yet, whose compared details are all the same.

- **Edit example** opens its details below, marked **Editing the example — not applied yet**.
  Changes there decide nothing until **Apply**; **Cancel** leaves the example as it was. **Fill in
  the sample** only puts the sample's details back in the editor, undoing the edits made there; it
  applies nothing.
- After applying other details, the panel shows **Your example**.

**From an enrollment** (the row menu's **See the rule that decided**, or **See the rule** in its
review), the panel is **Simulating the enrollment of …** and starts with the details the rules saw
when they decided that enrollment.

- **Back to the enrollment**, at the top of the panel, returns to that enrollment's review.
  **Approvals**, above the page title, returns to the list.
- **Recorded decision** names the rule and matrix version that decided the enrollment and what
  they decided, with the enrollment's status as the list or review showed it when an officer has
  decided since. It is context only: no rule is highlighted for it.
- **Recorded details · in the simulation** lists the details in use. **Try other details** opens
  them below, marked **Trying other details — not in the simulation yet**; they decide nothing
  until **Apply**, and **Cancel** discards them. **Fill in the recorded details** only puts the
  recorded details back in the editor, undoing the edits made there; it applies nothing.
- After applying other details, the panel shows **Other details · in the simulation**; the enrollment
  keeps its recorded details.

In both cases:

- **Current simulation** says which rule decides (**In the simulation, rule 3 decides.**, or that
  no rule fits and the last rule decides) and what the voter would be told; **Go to rule** scrolls
  to that rule. In the list, only that rule is highlighted, marked **Decides in the simulation**.
  While the simulation runs, or when it can't (the rules have a problem, or running it fails), no
  rule is highlighted.
- Editing, moving, adding or deleting rules, changing the compared details, saving and discarding
  never apply the details being edited: the details in use are decided again with the changed
  rules.

When the rules on screen are given exactly an enrollment's recorded details, the panel says
whether they now give the same decision as the recorded one. It doesn't compare when other
details are in use, when several registry voters were compared, or when a compared detail wasn't
recorded:

- A compared detail that the decision didn't record, for example one compared only since, is shown
  as **Not recorded**. It is never assumed to be the same: the rules treat it as differing in
  conditions on that detail, and don't count it among the details that differ.
- When the enrollment's ID gives first and middle name together (seafarer's book, driver's
  license, passport without a middle name), the middle name shows **Compared with the first
  name**. This follows the enrollment's ID type as it is now.
- When the recorded decision can't be read, the panel says so first and simulates the sample
  enrollment, headed **Sample enrollment — not their recorded details**.

The details in use are kept while the matrix is open. Leaving the matrix (back to the enrollment
or to the list) and opening it again starts from the enrollment's recorded details or the sample.
Reloading the page opens the election event on its first tab, or the tab named in the address, and
the simulation, its source enrollment and unsaved rule changes are lost.

### Change the matrix

Changing the matrix needs the `approval-matrix-write` permission. Without it the matrix is **View
only** and the simulation panel still works.

1. Add a rule with **Add rule**, or edit, move up, move down or delete a rule with the buttons on
   it. The editor says the rule in one sentence while you change it: add or remove conditions,
   choose the decision and what the voter is told, and select **Apply**. The compared details and
   the last rule can be changed too.
2. Try the changes in the simulation panel (see [Simulate an enrollment](#simulate-an-enrollment)).
3. The page shows that there are unsaved changes and what they are. **Discard changes** goes back
   to the saved version. **Save as version N** lists what changed and asks for confirmation.

Each save creates a new version and an entry in the election event's electoral log with the
version's number and SHA-256. Saved versions are never changed or deleted. New enrollments are
decided with the latest version from that moment on; enrollments that were already decided keep
their decision.

An election event that has never saved a matrix uses the built-in **version 1**, which decides as
the platform did before matrices were configurable:

| # | When | Then | The voter is told |
|---|---|---|---|
| 1 | Already enrolled, at most 1 detail differs | Reject | Already approved |
| 2 | Identity typed by hand | Send to a person | Identity not verified |
| 3 | All details match | Approve automatically | |
| 4 | Exactly 1 detail differs, embassy differs | Approve automatically | |
| 5 | Exactly 1 detail differs, embassy matches | Send to a person | No matching voter |
| 6 | Exactly 2 details differ, embassy differs | Send to a person | No matching voter |
| 7 | Exactly 2 details differ, middle name and last name differ | Send to a person | No matching voter |
| | Otherwise | Reject | No matching voter |

Until a version is saved, the details compared are the ones configured in the enrollment flow of
the election event's realm (`search-attributes`). The first save creates version 2.

A matrix can change while enrollment is open. Reviewers are not notified by the platform, so agree
on when changes may happen before enrollment opens.

## Why an enrollment was decided

The review of an enrollment names the approval matrix version and the rule that decided it, with
the rule's conditions, for example:

> Rule 5 of matrix version 1 · Exactly 1 detail differs · Embassy matches

**See the rule** opens the matrix simulating this enrollment's recorded details. The panel names
the recorded rule and version as context, and the list highlights only the rule that decides the
simulation with the rules on screen (see [Simulate an enrollment](#simulate-an-enrollment)).
Enrollments decided before this information was recorded don't show a rule.

## Election event exports

An export of the election event carries the matrix in force. Importing it saves that matrix as
version 1 of the new election event. Earlier versions are not exported.

## Enrollments that match no voter

An enrollment that matches **no voter of the registry** is decided by the approval matrix like any
other, and its built-in rules reject it. The `no-matching-voter-policy` setting of the census
lookup (`lookup-and-update-user`) is `REJECT` by default: the rejection stands and the applicant
gets the rejection notice. The COMELEC template keeps `REJECT`, because COMELEC's validation matrix
(Annex B) requires such an applicant to be disapproved automatically, with notice. A deployment that
wants these enrollments reviewed sets it to `PENDING_APPROVAL`: they then wait in the queue with the
reason *no matching voter*. See
[Scanovate Identity Verification](../../../integrations/scanovate_identity_verification_guide.md#after-the-identity-verification).

A voter who isn't in the registry yet has to be added to it before the enrollment can be approved;
otherwise, reject it.
