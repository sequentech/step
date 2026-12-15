<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Voter review and cast dialogs

Five settings that meet on the OVCS voting portal's review screen:

| Factor | Scope and field | Levels used | Read by (OVCS) | Default when absent |
|---|---|---|---|---|
| maximum | `contest` `max_votes` | 1, 2 | `sequent-core/src/ballot_codec/checker.rs` `check_under_vote_policy`; `voting-portal/src/services/UnfilledContests.ts:27-52`; contest legend `ui-essentials/src/ballot/Question.tsx:342-355`, `:473-477` | fixture value (1) |
| unfilled | `contest.presentation` `under_vote_policy` | `allowed`, `warn-and-confirm-in-review` | `UnfilledContests.ts`; `voting-portal/src/routes/ReviewScreen.tsx:366-374` | `allowed` (`sequent-core/src/ballot.rs:1741-1758`, `ContestPresentation::new()` at `:2098`) |
| confirmation | `election.presentation` `cast_vote_confirm` | `false`, `true` | `ReviewScreen.tsx:741-742`, `:366-374` | `false` |
| audit | `election.presentation` `audit_button_cfg` | `show`, `show-in-help` | `ReviewScreen.tsx:570-593` (row), `:1229-1254` (help), `:739-740` | `show` |
| order | `contest.presentation` `candidates_order` (+ `candidate.presentation` `sort_order`) | `alphabetical`, `custom` | `sequent-core/src/wasm/wasm.rs:487-541`, called from `ui-essentials/src/ballot/Question.tsx:287-298` | `alphabetical` (`ballot.rs:642-652`); a missing `sort_order` sorts as -1 |

The portal reads all these settings from the published ballot style (`ballot_eml`), not from the
live election (`voting-portal/src/services/PublishedBallots.ts:162-268`), so every case reads them
back from the published style before acting. The fixture (`packages/voting-load/fixtures/election.json`)
ships with `show-in-help`, `true`, `warn-and-alert` and `alphabetical`; each case overwrites
all five. `warn`, `warn-only-in-review`, `warn-and-alert`, `not-show` and `random` are left
to the election and ballot families (`random` has no literal expectation).

Fixed intention: one election with one council contest (Alice, Bob, Carol; at least 0).

Contest instructions: the fixture contest's description is the instruction "Vote for no more
than 1" (French "Votez pour au plus 1"), which the portal shows as written
(`.contest-description`, `Question.tsx:410-418`). Before every import in this directory
(`instructions.py`, keyword `Each contest's instruction follows its selection limit`), each such
inherited instruction is rewritten for its contest's `max_votes` in the portal's own wording
(`contest.paperBallot.voteForNoMoreThan` in `voting-portal/src/translations/en.ts:263-265` and
`fr.ts:217-219`). A description a case authors is never touched, and the import fails if an
inherited instruction still contradicts its limit. PC-01 to PC-08 and the matched companions read
the instruction ("Vote for no more than 1" or "2") and the contest legend ("Council seats Select up
to 1 option" or "2 options") on the voting screen.

Login precondition: the fixture's event realm sets `credential-input-policy` to `structured` (a
`ddd-ddd` PIN) and `credential-field-position` to `FIRST`, and the synthetic census passwords are not
PINs. Every browser case therefore authors the realm attribute `credential-input-policy=standard`
in the imported event (`The event realm asks voters for a plain password`). `standard` is the OVCS
login theme's own default
(`packages/keycloak-extensions/sequent-theme/src/main/resources/theme/sequent.voting-portal/login/login.ftl:10`).
The authored value is logged with the other fixture settings. The structured PIN login itself is
not exercised here.

The event realm's browser flow authenticates with the `multi-attribute-password-form`
authenticator. The OVCS theme renders one text field per match attribute
(`sequent.admin-portal/login/match-attributes.ftl:48`, `name="${name}"`), a `password` field
(`sequent.voting-portal/login/login.ftl:52`) and the `#kc-login` button (`:193`); the structured
PIN widget, when shown, is `#structured-password` (`sequent.admin-portal/login/resources/js/structured-credential.js:169`).
The battery fixture sets the match attribute to `username` (`scripts/e2e/journeys/fixtures.py`).
The field order the realm asks for does not matter: fields are filled by name. The login helper
fails before submitting if a named field is missing, or if the realm shows the PIN field and the
password is not digits. If the election list does not appear after sign-in, the failure names the
page path and Keycloak's visible error text, never field values. A diagnostic screenshot is kept
only for failed cases, and the screenshot guard still refuses Keycloak pages.
One fresh synthetic voter per case picks Alice only, challenges one ballot, starts again,
picks Alice only and casts. Rule at cast (`ReviewScreen.tsx:366-374`): unfilled positions
dialog first; accepting it casts directly (`:357-362`); otherwise the cast confirmation when
`cast_vote_confirm` is true.

## Products

The same suites and libraries serve OVCS and release 10.1 (`scripts/e2e/product`, overridden by
`STEP_E2E_PRODUCT`; see `../common/product.py`). Stories quote the OVCS portal; keywords compare
what the product under test shows:

- Next's dialog title and the explicit-invalid review note: `observations.portal_text` maps
  "Your vote is invalid or blank" to "Invalid or blank vote" and "This selection will be counted
  as an invalid vote" to "Selection marked will be considered invalid vote." on release 10.1.
- Contest instructions: release 10.1 has no `voteForNoMoreThan` translation, so `instructions.py`
  rewrites the inherited instruction in the fixture's own wording there.
- The unfilled-positions dialog's paper (`PortalVoter.dialog_paper`) and the applied-slate notice
  (`BallotLayout`) use each product's own class.
- Stored ballots and channels come from `BatteryElection.stored_ballots()` and
  `voters_by_channel()`, which read the administrator's `sequent_backend_cast_vote` on 10.1.

Cases only one product supports carry `product:ovcs` or `product:release-10.1`: the whole of
`voter-options.robot` (OVCS-only event options), and the two variants of P20c (OVCS's review
repeats the random contest order, 10.1's does not) and K1b (Not started on OVCS, Closed on 10.1).

## Suites

| Suite | Lane and tags | What it runs |
|---|---|---|
| `cast-dialogs.robot` | `lane-browser nightly layer:portal-behaviour`; PC-03 and PC-08 also `pr four-corner` | PC-01..PC-08, a 2^(5-2) fraction, in Chromium on the OVCS voting portal |
| `matched-companions.robot` | `lane-browser nightly pr matched-pair layer:portal-behaviour` | PC-08a (order), PC-08b (audit), PC-04c and PC-07c (confirmation, four corners with PC-03/PC-08) |
| `review-rules.robot` | `lane-core layer:core-library` | all 32 combinations through ballot-style publication and the voting-screen and under-vote checks |
| `review-refusals.robot` | `lane-core expected-refusal layer:expected-refusal` | unknown unfilled-positions policy and candidate order refused at publication; the unknown audit button setting and non-boolean confirmation are refused in `election/election_publication.robot` |
| `ballot-layout.robot` | `lane-browser companion nightly layer:portal-behaviour` | presentation companions P1-P22, S1, S2, K1, below |
| `ballot-behaviour.robot` | `lane-browser nightly layer:portal-behaviour` | BB1-BB9: blank, invalid, packed, write-in, rank, over-vote, checkable and gold-level behaviour, below |
| `voter-options.robot` | `lane-browser nightly layer:portal-behaviour` | VO-1..VO-4: OVCS-only voter options, below (VO-4 also `needs-credential-issuer`) |

Each browser case: import its own election event (`BatteryElection`), set the five settings,
read them back from the published style, open online voting, sign in as its own voter in a
new browser context, check the listed order, the absence of a warning before review, the
review contents and the audit button's place, challenge one ballot and verify it outside the
portal with `battery_audit_ballot` (meaning, under-vote alert, ballot ID equal to the one on
the review screen, a copy with an altered opening failing verification, nothing stored),
start again, cast, check the dialog at cast, one stored ballot equal to the receipt, and the
tally (Alice 1, Bob 0, Carol 0). Each browser suite sets `Test Timeout 10 minutes`, except `ballot-behaviour.robot` (20 minutes, several elections per case) and `voter-options.robot` (15 minutes).

Stored ballots: OVCS dropped `sequent_backend_cast_vote`
(`hasura/migrations/backend-db/1791308916074_drop_table_sequent_backend_cast_vote`); accepted
ballots live in the ballot box (`ballot_box_ballot`, `packages/electoral-log/src/adapters/ballot_box.rs:139-148`).
The cases read them through `BatteryElection.stored_ballots()` (each census voter's own view) and
`voters_by_channel()` (distinct voters per channel). A receipt is compared with a stored ballot ID
only when the row carries the ballot box's own ID (`ballot_id_source` "box"); under signed receipts
the box withholds it, so VO-2 checks voter, election and status, and the on-screen receipt by itself.

## Running

Core lane (needs only the `battery_audit_ballot` example binary, found through
`STEP_BALLOT_AUDIT_BIN`, `$STEP_E2E_BIN_DIR` or `.cache/battery-target/debug/examples`):

    python3 -m robot --pythonpath . --include lane-core scripts/e2e/robot/battery/portal
    python3 -m unittest scripts.e2e.robot.battery.portal.test_observations \
        scripts.e2e.robot.battery.portal.test_ballot_layout \
        scripts.e2e.robot.battery.portal.test_ballot_behaviour \
        scripts.e2e.robot.battery.portal.test_schema_shape \
        scripts.e2e.robot.battery.portal.test_shared_fixtures \
        scripts.e2e.robot.battery.portal.test_browser_session

Browser lane: `scripts/e2e/run.sh --lanes browser` with
`STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-robot-portal.yml`. The overlay
builds the OVCS voting and admin portals with `packages/Dockerfile.prod` and starts the
pinned Playwright image's `run-server`. The browser shares the voting portal's network
namespace, so it reaches the portals at `http://localhost:3000` and `http://127.0.0.1:3002`
(the `.env.development` URLs the realms accept, and secure contexts for keycloak-js), and
Keycloak, Hasura and MinIO by their Compose names. Robot runs in `driver` and connects through
`PORTAL_BROWSER_WS_ENDPOINT`. Without that variable the session launches a local Chromium
(`CHROMIUM_EXECUTABLE_PATH` optional). `requirements-browser.txt` pins the Playwright client
and greenlet by hash.

## Screenshots

Kept in the Robot output directory only when the case passes, each taken after the step
before it asserted the state shown, and embedded in `log.html` at case teardown:

| Case | File | Taken after |
|---|---|---|
| PC-08 | `browser/demo-PC-08/01-after-login-election-list.png` | sign-in reached the election list |
| PC-08 | `browser/demo-PC-08/02-voting-screen-candidates.png` | candidates listed Alice, Bob, Carol |
| PC-08 | `browser/demo-PC-08/03-review.png` | review shows Alice only |
| PC-08 | `browser/demo-PC-08/04-ballot-id-help-audit.png` | audit button found in the ballot ID help |
| PC-08 | `browser/demo-PC-08/05-audit-screen.png` | challenged ballot verified, meaning and ballot ID checked |
| PC-08 | `browser/demo-PC-08/06-unfilled-positions-dialog.png` | dialog at cast is "unfilled positions: Council seats 1 of 2" (the dialog alone) |
| PC-08 | `browser/demo-PC-08/07-receipt.png` | one stored ballot equal to the receipt (the tally is checked afterwards; a failure there discards it) |
| PC-08a | `browser/PC-08a-custom-order.png` | candidates listed Carol, Alice, Bob |
| PC-04c | `browser/PC-04c-cast-confirmation.png` | dialog at cast is the cast confirmation (the dialog alone) |

The two dialog screenshots capture only the dialog element, never the review of the ballot
being cast behind it. The second review's ballot ID is not logged; only the receipt's ID is.

The audit screen prints the challenged (never cast) auditable ballot as JSON in
`.auditable-ballot-data` (`voting-portal/src/routes/AuditScreen.tsx:320-321`); the screenshot
paints that element over. It also shows that ballot's ID.

## Secrets and artifacts

- The synthetic census sets each voter's password to the username; `keycloak_login` takes it
  as a Python value. No credential is a Robot argument or variable, and none is logged.
- Screenshots are refused (`observations.capture_refusal`, unit-tested) on any Keycloak host
  or `/realms/` path, with a password field on the page, or with `code`, `state`, `token`,
  `session_state` or `password` in the address. Failure messages name the page path only,
  never the query or fragment.
- No Playwright trace, HAR or video is recorded. No request header is logged.
- The challenged ballot and every ballot-tool request and answer live in a private
  `mkdtemp` directory outside the Robot output, removed at teardown. Only the decoded meaning
  and the verification verdict are logged. The cast ballot is never opened; only its ballot
  ID as shown on the receipt and in `sequent_backend_cast_vote` is compared.

## Shared browser session (`browser_session.py`)

The admin lane imports these; their signatures are stable:

| Function | Purpose |
|---|---|
| `browser()` | the run's single browser (remote via `PORTAL_BROWSER_WS_ENDPOINT`, else local), closed at exit |
| `new_page()` / `close_page(page)` | a fresh context (no cookies or storage, 1280x900, en-US, downloads on) and its teardown |
| `first_visible(page, {name: selector}, timeout_ms)` | name of the first visible choice; failure names the path only |
| `keycloak_login(page, {input name: value}, password)` | fills a Keycloak login form (plain or structured PIN password) and submits |
| `screenshot(page, name, mask=())` | guarded capture staged for `<output>/<name>.png`; each mask selector must match exactly one element |
| `publish_screenshots(passed)` | call at case teardown: moves staged screenshots into the output and embeds them, or discards them |
| `path_of(page)`, `TRANSITION_MS`, `ACTION_MS` | page path without query or fragment; timeouts |

## Reusing the voter ballot in other families

`voter-ballot.resource` opens the OVCS portal's ballot for a freshly imported event as its
first synthetic voter, in a fresh browser context:

    *** Settings ***
    Resource    ../portal/voter-ballot.resource
    *** Test Cases ***
    Example
        A synthetic election event with 1 eligible voters
        The contest setting "presentation.<field>" is <value>
        The ballot of the imported event is open for its voter
        The heading elements should read    <text>    <text>
        The page should show "<text>"
        A screenshot named <case>-<state> is saved
        [Teardown]    Close the voter ballot

The screenshot lands in `browser/<case>-<state>.png` under the Robot output.
DOM reads go by ARIA role and visible text (`texts_by_role`, `shows_text` in
`browser_session.py`), not by styling classes. From Python, `PortalVoter.open_ballot()`
returns the Playwright page.

## Presentation companions (`ballot-layout.robot`)

Forty-eight `lane-browser companion` cases observe ballot presentation fields that other
families only read back. P1-P11 (22 cases) each import their own event. P12-P22 and S1-S2 (26
cases, plus K1a/K1b) read their own election inside one of three shared events, `contest-looks` (14
elections), `orders-and-languages` (9) and `slates` (5); see "Shared events" below. The voter's choice stays fixed (Alice
for Council seats, plus Dan where a second contest exists). Each case requires that the review
lists exactly that choice and that the challenged ballot, opened outside the portal, selects
exactly those stored candidate ids. The DOM carries no candidate id (React `useId` in
`ui-essentials/src/components/Candidate/Candidate.tsx`), so identity is checked in the decoded ballot. No companion casts, so none tallies. P11 adds a second election (School board, contest Board
seats for Dan and Eve) for the same voter. The voter opens City council by its title, and the
challenged ballot is verified against that election's own published ballot style.

Browser case count (dry run of this tree): `ballot-layout.robot` 50, `ballot-behaviour.robot` 21,
`cast-dialogs.robot` 8, `matched-companions.robot` 4 and `voter-options.robot` 4, so 87 portal
cases. Six of them carry `pr` (PC-03, PC-04c, PC-07c, PC-08, PC-08a, PC-08b); the rest run in the
nightly `lane-browser` set.

| Pair | Field | Screen element compared |
|---|---|---|
| P1a/P1b | `contest.presentation.pagination_policy` (+ contest `sort_order`) | contest titles per voting page |
| P2a/P2b | `candidate.presentation.invalid_vote_position` (`top`/`bottom`) | top or bottom invalid-option block |
| P3a/P3b | `election.presentation.start_screen_title_policy` | start screen title |
| P4a/P4b | `election.presentation.security_confirmation_policy` | declaration checkbox, Start Voting enabled |
| P5a/P5b | `election.presentation.voting_screen_back_policy` | where Back on the first voting page leads |
| P6a/b/c | `contest.presentation.collapsible_lists` | list toggle state, Alice visible |
| P7a/P7b | `contest.presentation.enable_checkable_lists` | the list's own checkbox |
| P9a/b/c | `election`/`contest` `presentation.i18n` descriptions, `election.description` | start screen and contest descriptions, English, French, plain |
| P10a/P10b | `contest.presentation.types_presentation` (names, order, subtypes) | list and subtype headings |
| P11a/P11b | `election.presentation.sort_order` with `event.presentation.elections_order=custom` | order of the election list (`.election-item .election-title`, `ui-essentials/src/components/SelectElection/SelectElection.tsx:325`) |
| P12a/P12b | `contest.description` without an English i18n description | contest description, or none |
| P13a/P13b | `contest.presentation.candidates_icon_checkbox_policy` | round icon on every candidate, or on none (`Candidate.tsx:395-414`) |
| P14a/P14b | `contest.presentation.columns` | computed `column-count` of `.candidates-singles-container` at 1280 px (`ui-essentials/src/ballot/Question.tsx:95-103`, theme `lg` 1170) |
| P15a/P15b | `types_presentation.subtypes_presentation.sort_order` | subtype heading order (`ui-essentials/src/ballot/AnswersList.tsx:178-180`) |
| P16a/P16b | `contest.presentation.shuffle_categories` | list headings over 8 visits: one configured order, or one set in at least 2 orders |
| P17a/P17b | `election.presentation.language_conf.default_language_code` | start screen description for an English reader (`StartScreen.tsx:57-62`) |
| P18a/P18b | `contest.presentation.max_selections_per_type` | the challenged ballot's per-type error |
| P19a/P19b | `contest.presentation.candidates_selection_policy` | marks left after clicking Alice then Bob |
| P20a/b/c | `election.presentation.contests_order` | contest order on the review (`ReviewScreen.tsx:1145`, `services/ContestsOrder.ts:66-71`) |
| P21a/P21b | `contest.presentation.shuffle_category_list` | candidate order of the north list over 8 visits |
| P22a/P22b | `types_presentation.name`, `subtypes_presentation.name` (no `name_i18n`) | list and subtype headings: the keys `north`, `south`, `incumbent` with or without a configured name (`AnswersList.tsx:162-172`, `:186`, `:222`; ui-core `translate.ts:9-26`) |
| S1a/S1b | `election.annotations.sequent.slates.mobile_candidate_lists` | at 390 px, each slate card's list toggle (`aria-expanded`) and list visibility (`SlateCandidateList.tsx:68-90`) |
| K1a/K1b | `voting_channels.kiosk` (event on; election on / off) | signing in at `login?kiosk` (client `voting-portal-kiosk`, `AuthContextProvider.tsx:276-320`): the kiosk election is Open and casts; one ballot is stored for it and its one voter is counted on the KIOSK channel and no other (`BatteryElection.voters_by_channel`); the withheld election reads Not started and has no vote button (`ElectionSelectionScreen.tsx:197-199`, `VotingAvailability.ts:27-32`) and, with no way to cast, stores nothing (the service's own channel check is not exercised) |
| S2 | slate `id`, `name` | each card's `data-slate-id` and `.slate-name` (`SlateChooser.tsx:236-252`); in a French-default election an English reader sees the French name of a slate with no English one (`ui-core services/slates.ts:13-31`); import refuses a slate with no name in its election's default language (`sequent-core election_config/slates/election.rs:85-112`), which `test_shared_fixtures.py` checks offline; choosing the slate selects its member |

The random orders (P16b, P20c, P21a) are unseeded, so no single order is asserted. P16b and P21a
open the voting screen 8 times from the start screen and require the same set every time and at
least two different orders; with three items, 8 identical orders have probability 6^-7. OVCS draws
a random contest order once per ballot and browser session and the review repeats it
(`voting-portal/src/services/ContestsOrder.ts:38-53`, `:66-71`), so P20c asserts the set and that
the review lists the contests in the order the voting pages showed them: a property of any draw.

`contest.presentation.show_points` has no voting-portal reader; its published read-back is the
options stream's. P8, event branding, belongs to the contracts stream.

### Shared events

`the "<election>" election of the shared <name> event` prepares the event once per run with the
suite keyword `The <name> event` (one import, key ceremony and publication), then the case reads
that event as its own and opens its election by its exact title. Every added election, contest
and candidate is copied from the fixture as it was before any setting, so no election inherits
another's values. A failed preparation is remembered (`shared_events.py`): the case that
prepared it and every later case that needs it fail with the same reason; none is skipped. Run
alone, a case prepares its event itself. The first case of each event carries the preparation,
so the suite's `Test Timeout` is 25 minutes. Only K1a casts, once, in its own election, so the one voter of a shared event can open
every other election. The `slates` event offers the kiosk channel and opens it after
publication (`update-event-voting-status --voting-channel KIOSK`). With seal at close, only
the election that enables kiosk voting opens that channel (Windmill
`election_event_status.rs:1949-1965`). The other four keep their initial kiosk status.
K1b checks that the withheld election reads **Not started** without a vote button, while
the offered election reads **Open** (OVCS; on release 10.1 the KIOSK channel opens in every
election and the withheld one reads **Closed**, see "Products" below). The portal and Keycloak kiosk URLs are
empty in the overlay, so the kiosk entry stays on the same portal and Keycloak
(`global-settings.json:8-9`, `utils/kioskUrls.ts`). The fixture realm carries the
`voting-portal-kiosk` client and its browser flow; import points it at the voting portal
(`sequent-core services/keycloak/realm.rs:945-949`).

Imports for this suite: 22 (P1-P11) + 3 shared, down from 22 + 26. Estimated browser time,
not measured: about 5 minutes per own-event case and about 1.5 minutes per shared-event case
plus about 6 minutes per shared preparation, so roughly 110 + 39 + 18 = 167 minutes for the
48 cases, against roughly 240 with an event per case.

## Ballot behaviour (`ballot-behaviour.robot`)

BB1, BB2 and BB5 have one case per value: each reads its own election in a shared event
(`blank-policies` 4 elections, `invalid-policies` 7, `rank-policies` 4), so a failing value hides
no other. BB3, BB4 and BB6-BB9 are one event per case whose elections differ only in the setting
under test (`a council election "<title>" whose contest setting "<path>" is <value>`), visited in
turn by one voter; BB8 and BB9 cast, so they keep their own events. The voter marks only what the screen offers, presses Next, and the case compares what Next
led to (`the review`, `a warning "<title>" the voter may continue past`, `a refusal "<title>"`),
the review's notes, and the challenged ballot decoded by `battery_audit_ballot` (selected stored
candidate ids, ranks, flags, error and alert keys, write-ins). BB8 and BB9 cast for real and
compare the receipts with the stored ballots.

Review notes are read as the OVCS `WarnBox` renders them (`ui-essentials WarnBox.tsx:98-106`,
from `ui-essentials/src/ballot/InvalidErrorsList.tsx:235-266`): the visually hidden severity label (`.warn-box-severity`,
e.g. "Information") and the message are compared separately, with exact equality, plus the
note's message key (`data-warn-id`), and the review must show exactly one note.

| Case | Setting | Values | Where the value changes the ballot |
|---|---|---|---|
| BB1a-d | `contest.presentation.blank_vote_policy` | one value each | dialog at Next, review note, decoded alert |
| BB2a-e | `contest.presentation.invalid_vote_policy` | one value each | under `allowed-with-exclusive-explicit` marking Alice clears the invalid mark: the same clicks decode as valid instead of explicitly invalid |
| BB2f/g | `contest.presentation.invalid_vote_policy` | allowed, warn | an implicit over-vote error reaches the review under allowed and is warned about under warn; the explicit mark alone (BB2c) cannot tell them apart (`voting_screen.rs:233-244`) |
| BB3 | `election.presentation.blank_ballots_policy`, `decline_to_vote_policy` (packed contests) | enabled, disabled | the whole-ballot blank mark in the decode; the decline control |
| BB4 | `contest.presentation.allow_writeins` | true, false | write-in field; decoded text `ZOE PARK` for "Zoë Park" |
| BB5a-d | `duplicated_rank_policy`, `preference_gaps_policy` | one value each | warning or refusal at Next; decoded ranks and error keys |
| BB6 | `contest.presentation.over_vote_policy` | all four | third mark kept or not made; warning or refusal; decoded selection |
| BB7 | `contest.presentation.enable_checkable_lists` | `allow-selecting-lists`, `disabled` | candidate and list checkboxes |
| BB8 | `election.presentation.cast_vote_gold_level` | both | plain receipt and an empty gold ballot box at sign-in, then the gold receipt and exactly the two receipt IDs in storage |
| BB9 | `contest.presentation.blank_vote_policy` | allowed (control), not-allowed | the same empty ballot casts (1 stored) or is blocked at Next with no cast button; with no way to cast, 0 stored follows from the block, not from a server-side refusal |

Positive cases, where the setting changes the decoded ballot: BB2 (`Invalid exclusive` decodes
valid where `Invalid allowed` decodes explicitly invalid) and BB3 (the whole-ballot blank mark,
and the review's "Blank ballot" against "Blank Vote", `Question.tsx:489-491`, `:509-515`). The
blocked case is BB9: after the block at Next it counts `sequent_backend_cast_vote` rows per election
(`the stored ballots should be    Blank cast allowed holds 1 ballot    Blank cast refused holds 0 ballots`).

BB5 sets the invalid, blank and over-vote policies to values that never block
(`sequent-core util/voting_screen.rs:96-131`), and every scenario ranks Alice first: the voting
screen counts only first-rank choices as selections (`voting_screen.rs:61-65`), so a ballot
without a first rank would be read as an empty contest. Each warned/refused pair differs only in
the rank policy under test.

Not observable in the voting portal, left to the ballot stream's service and contract cases:
`cumulative_number_of_checkboxes` (one checkbox per candidate, `Candidate.tsx:401-430`; read by
the codec, `contest_context.rs:127`) and `base32_writeins` (no voting-portal reader; codec
`ballot.rs`). `election.presentation.css` has no voting-portal reader (the portal applies only
the event's CSS, `App.tsx:87-89`, `EventBranding.tsx:45`); results publication reads it
(`windmill/src/services/results_publication.rs:751-757`).

Companion selectors (OVCS): `.screen-title-text` and `.screen-description`
(`ui-essentials/src/ballot/StartLayout.tsx:108`, `:112`); `.security-confirmation-checkbox`
(`voting-portal/src/components/SecurityConfirmation/SecurityConfirmation.tsx:55`);
`.voting-screen .back-button` (`ui-essentials/src/ballot/BallotActions.tsx:104`, `.voting-screen` at
`ui-essentials/src/ballot/BallotScreenLayout.tsx:68`); `.contest-title-text` and
`.contest-description` (`ui-essentials/src/ballot/Question.tsx:366`, `:412`);
`.candidates-top-blank-invalid` and `.candidates-bottom-blank-invalid` (`Question.tsx:480`, `:618`);
`.candidates-list-toggle` (with `aria-expanded`), `.candidates-list-title` and
`.candidates-list-checkbox` (`ui-essentials/src/components/CandidatesList/CandidatesList.tsx:198`,
`:220`, `:261`); `.candidates-subtype-title` (`ui-essentials/src/ballot/AnswersList.tsx:229`); the
chosen slate's status `.slate-apply-status` (`voting-portal/src/components/SlateChooser/SlateApplyAction.tsx:121-129`).
A French case passes `lang=fr`, which takes precedence over browser detection
(`ui-core/src/services/i18n.ts:280-284`).

## OVCS voter options (`voter-options.robot`)

Event options OVCS adds, observed where the voter meets them. Each value of an event option needs
its own event, so four stories take every value, each one event and one voter who marks Alice,
challenges that ballot, opens it outside the portal, then marks Alice again and casts.

| Option | VO-1 | VO-2 | VO-3 | VO-4 | What the voter observes (OVCS source) |
|---|---|---|---|---|---|
| `event.presentation.voter_signing_policy` | `no-signature` | `with-signature` | `with-signature` | `with-credential` | in the challenged ballot: no signature; the browser's signing key and signature; those and the platform's credential, cast enabled only once present (`voting-portal/src/hooks/useEncryptBallotForReview.ts:41-71`, `useVoterCredential.ts:46-52`, `ReviewScreen.tsx:839-841`) |
| `event.presentation.receipts.policy` | `disabled` | `signed-by-ballot-box` | `disabled` | `disabled` | the review's ballot ID: the hash, or the ballot box's short ID; the audit download's receipt naming that ID and the recomputed hash; the receipt's ID kind (`useReceiveBallot.ts:54-90`, `ReviewScreen.tsx:851-860`, `AuditScreen.tsx:180-190`, `ui-core/src/services/ballotId.ts:8-36`) |
| `event.presentation.screen_capture_policy` | `disabled` | `warn` | `warn-and-mask` | `disabled` | start-screen notice "Your ballot is secret", ballot watermark, PrintScreen reminder, cover when the window loses focus, print block (`components/CaptureProtection/`) |
| `event.presentation.audio_instructions_policy` | `disabled` | `recorded` | `recorded-or-synthesized` | `disabled` | start-screen instructions: none; none without a recording (recorded never synthesizes); the portal's start-screen text as a transcript (`ScreenAudioInstructions.tsx:118-122`, ui-core `audioInstructions.ts:100-115`) |
| `event.presentation.voter_accessibility_settings_policy` | `disabled` | `enabled` | `enabled` | `disabled` | the header's accessibility button; choosing text size Large sets `data-a11y-text-size` (`ui-essentials/src/components/Header/Header.tsx:215-218`, ui-core `accessibilitySettings.ts:131-143`) |
| `contest.presentation.candidates_layout` | `list` | `paper-grid` | `list` | `list` | candidate rows, or a numbered paper grid headed "Vote for no more than 1" (`ui-essentials/src/ballot/paperGrid.ts:68-74`, `Question.tsx:394-405`, `:545-560`) |

The published `ballot_box_key` (VO-2) and `voter_credential_issuer` (VO-4) are what the portal
checks the receipt and the credential against before it shows the ballot ID or enables cast.
The native audit tool (`battery_audit_ballot`) keeps `voter_signing_pk`, `voter_ballot_signature`
and `voter_credential` but verifies none of them. VO-4 (tag `needs-credential-issuer`, run with
`STEP_E2E_CREDENTIAL_ISSUER=test`) also requires the published issuer key to equal the test issuer's
(`STEP_E2E_CREDENTIAL_ISSUER_PUBLIC_KEY_FILE`) and the credential to name that key's id and version and
the ballot's signing key; the issuer's signature is the portal's own check.

Not credited: `audio_instructions_policy` `recorded` (VO-2 has no recording, so it looks like `disabled`; giving it one needs an upload the harness does not do yet) and `contest.presentation.base32_writeins` (BB4's two elections decode to the same text through the same codec; telling them apart needs the opened plaintext digits, which the native audit tool does not return). Both rows stay open.
Not exercised:
`receipts.checks_period_policy` and `checks_available_until` (read by the ballot locator,
`voting-portal/src/routes/BallotLocator.tsx:766-767`, and ui-core `ballotChecks.ts:43-46`, after
cast; no case here opens the locator), so those rows stay open.

## Selectors (OVCS)

| Selector | Source |
|---|---|
| `#kc-login`, `#structured-password`, `input[name=password]` | `keycloak-extensions/sequent-theme/.../sequent.voting-portal/login/login.ftl:193`, `:52`; `.../sequent.admin-portal/login/resources/js/structured-credential.js:169` |
| `.election-item .click-to-vote-button` | `ui-essentials/src/components/SelectElection/SelectElection.tsx:321`, `:477` |
| `.start-voting-button` | `voting-portal/src/components/StartActions/StartActions.tsx:74` |
| `.demo-dialog` | `voting-portal/src/routes/StartScreen.tsx:151` |
| `.security-confirmation-checkbox input[type=checkbox]` | `voting-portal/src/components/SecurityConfirmation/SecurityConfirmation.tsx:55` |
| `.voting-screen .contest .candidate-item`, `.candidate-title`, `input.candidate-input` | `ui-essentials/src/ballot/BallotScreenLayout.tsx:68`; `ui-essentials/src/ballot/Question.tsx:393`; `ui-essentials/src/components/Candidate/Candidate.tsx:220`, `:225`, `:400` |
| `.voting-screen .next-button` | `ui-essentials/src/ballot/BallotActions.tsx:127` |
| `.ballot-validation-dialog .dialog-paper` | `voting-portal/src/routes/VotingScreen.tsx:584`, `:595`; `ui-essentials/src/components/Dialog/Dialog.tsx:183` |
| `.review-screen`, `.cast-ballot-button`, `.review-actions .actions-container .audit-button` | `ui-essentials/src/ballot/ReviewLayout.tsx:206`; `ui-essentials/src/ballot/ReviewActions.tsx:117`, `:90`, `:91`, `:105` |
| `.hash-text`, `.hash-help-button` | `ui-essentials/src/components/BallotHash/BallotHash.tsx:250`, `:256` |
| `.review-ballot-id-help-dialog` | `voting-portal/src/routes/ReviewScreen.tsx:1224` |
| `.audit-ballot-dialog .ok-button`, `.confirm-cast-ballot-dialog .ok-button` | `ReviewScreen.tsx:163`, `:600`; `Dialog.tsx:264` |
| `.unfilled-contests-dialog .dialog-paper`, `.unfilled-contest`, `.unfilled-contest-name`, `.unfilled-contest-count` | `voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx:13`, `:55`, `:68`, `:69`, `:72` (a styled ui-essentials Dialog) |
| `.audit-screen .download-auditable-ballot-button`, `.restart-voting-button`, `.auditable-ballot-data` | `voting-portal/src/routes/AuditScreen.tsx:304`, `:103`, `:320` |
| `.confirmation-screen .ballot-id-value-desktop` | `ui-essentials/src/ballot/ConfirmationLayout.tsx:195`, `:287` |
| `.contest-description`, `.candidates-legend` | `ui-essentials/src/ballot/Question.tsx:412`, `:473` |

`test_selectors.py` checks offline that every class the libraries select is rendered by the OVCS
voting portal, ui-essentials or the Keycloak theme.

## Execution record

These suites have not yet run on OVCS. Results live in the reports of each run (the strict
coverage job's `coverage.md` and `coverage.json`, and the per-shard reports), not here.

The ballot list's entry diagnostic is kept: if no election card appears after sign-in, the case
fails either as `PRODUCT WARNING at entry` (the ballot list shows the portal's
`electionSelectionScreen.errors.unableToFetchData` text and no card) or as `HARNESS TIMEOUT at
entry`. Both list the ballot list's requests by allowlisted GraphQL operation (GetVoterStatus,
GetCastVotes, GetSupportMaterials, GetSupportMaterialsAcknowledgment; anything else is "other"),
with the HTTP status class, whether the answer carried GraphQL errors and their categories from an
allowlist of `extensions.code` values. At most 20 requests are recorded; an answer over 256 KiB is
not read. Variables, messages, data, addresses and tokens are never recorded. There is no wait,
reload or retry, and no assertion changes.
