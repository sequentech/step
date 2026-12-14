<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Voter review and cast dialogs

Five settings that meet on the release voting portal's review screen:

| Factor | Scope and field | Levels used | Read by (release/10.1) | Default when absent |
|---|---|---|---|---|
| maximum | `contest` `max_votes` | 1, 2 | `sequent-core/src/ballot_codec/checker.rs` `check_under_vote_policy`; `voting-portal/src/services/UnfilledContests.ts` | fixture value (1) |
| unfilled | `contest.presentation` `under_vote_policy` | `allowed`, `warn-and-confirm-in-review` | `UnfilledContests.ts`; `voting-portal/src/routes/ReviewScreen.tsx:410-418` | `allowed` (`sequent-core/src/ballot.rs:1369-1386`, `ContestPresentation::new()` at `:1719`) |
| confirmation | `election.presentation` `cast_vote_confirm` | `false`, `true` | `ReviewScreen.tsx:678`, `:410-418` | `false` |
| audit | `election.presentation` `audit_button_cfg` | `show`, `show-in-help` | `ReviewScreen.tsx:675`, `:554`, `:987-999` | `show` in the portal (`:675`) and the admin form (`admin-portal/src/resources/Election/ElectionDataForm.tsx:271`) |
| order | `contest.presentation` `candidates_order` (+ `candidate.presentation` `sort_order`) | `alphabetical`, `custom` | `sequent-core/src/wasm/wasm.rs:483-541` | `alphabetical` (`ballot.rs` ~607-616); a missing `sort_order` sorts as -1 |

The portal reads all four presentation settings from the published ballot style
(`ballot_eml`), not from the live election, so every case reads them back from the
published style before acting. The fixture (`packages/voting-load/fixtures/election.json`)
ships with `show-in-help`, `true`, `warn-and-alert` and `alphabetical`; each case overwrites
all five. `warn`, `warn-only-in-review`, `warn-and-alert`, `not-show` and `random` are left
to the election and ballot families (`random` has no literal expectation).

Fixed intention: one election with one council contest (Alice, Bob, Carol; at least 0).

Login precondition: the release fixture's event realm sets `credential-input-policy` to
`structured` (a `ddd-ddd` PIN), and the synthetic census passwords are not PINs. Every browser
case therefore authors the realm attribute `credential-input-policy=standard` in the imported
event (`The event realm asks voters for a plain password`). `standard` is the release login
theme's own default (`keycloak-extensions/sequent-theme/src/main/resources/theme/sequent.voting-portal/login/login.ftl:10`),
and windmill keeps an imported realm's attributes (`windmill/src/services/import/import_election_event.rs`,
`sanitize_imported_event_realm` clones the uploaded realm and reconciles only roles and
mappers). The authored value is logged with the other fixture settings. The structured PIN
login itself is not exercised here.

The event realm's browser flow (fixture `sequent browser flow`) authenticates with the
`multi-attribute-password-form` authenticator (`keycloak-extensions/message-otp-authenticator/.../MultiAttributePasswordAuthenticator.java`).
It renders the theme's `login.ftl` with one text field per match attribute
(`sequent.admin-portal/login/match-attributes.ftl:48`, `name="${name}"`) and a `password`
field (`login.ftl:44`). The battery fixture sets the match attribute to `username`
(`scripts/e2e/journeys/fixtures.py`). The census password is the username, and the plurality
case's own form login, which submits the same values, passed on a real stack. The login helper
fails before submitting if a named field is missing, or if the realm shows the PIN field and
the password is not digits. If the election list does not appear after sign-in, the failure
names the page path and Keycloak's visible error text, never field values. A diagnostic
screenshot is kept only for failed cases, and the screenshot guard still refuses Keycloak
pages.
One fresh synthetic voter per case picks Alice only, challenges one ballot, starts again,
picks Alice only and casts. Rule at cast (`ReviewScreen.tsx:410-418`): unfilled positions
dialog first; accepting it casts directly (`:401-406`); otherwise the cast confirmation when
`cast_vote_confirm` is true.

## Suites

| Suite | Lane and tags | What it runs |
|---|---|---|
| `cast-dialogs.robot` | `lane-browser nightly layer:portal-behaviour`; PC-03 and PC-08 also `pr four-corner` | PC-01..PC-08, a 2^(5-2) fraction, in Chromium on the release voting portal |
| `matched-companions.robot` | `lane-browser nightly pr matched-pair layer:portal-behaviour` | PC-08a (order), PC-08b (audit), PC-04c and PC-07c (confirmation, four corners with PC-03/PC-08) |
| `review-rules.robot` | `lane-core layer:core-library` | all 32 combinations through release ballot-style publication and the release voting-screen and under-vote checks |
| `review-refusals.robot` | `lane-core expected-refusal layer:expected-refusal` | unknown unfilled-positions policy and candidate order refused at publication; the unknown audit button setting and non-boolean confirmation are refused in `election/election_publication.robot` |
| `ballot-layout.robot` | `lane-browser companion nightly layer:portal-behaviour` | presentation companions P1-P21, below |
| `ballot-behaviour.robot` | `lane-browser nightly layer:portal-behaviour` | BB1-BB8: blank, invalid, packed, write-in, rank, over-vote, checkable and gold-level behaviour, below |

Each browser case: import its own election event (`BatteryElection`), set the five settings,
read them back from the published style, open online voting, sign in as its own voter in a
new browser context, check the listed order, the absence of a warning before review, the
review contents and the audit button's place, challenge one ballot and verify it outside the
portal with `battery_audit_ballot` (meaning, under-vote alert, ballot ID equal to the one on
the review screen, a copy with an altered opening failing verification, nothing stored),
start again, cast, check the dialog at cast, one stored ballot equal to the receipt, and the
tally (Alice 1, Bob 0, Carol 0). Each browser suite sets `Test Timeout 10 minutes`, except `ballot-behaviour.robot` (20 minutes, several elections per case).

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
builds the release voting and admin portals with `packages/Dockerfile.prod` and starts the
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
| PC-08 | `browser/explorer-pc08/ballot-screen.png` | real ballot body only, before any selections: Alice, Bob and Carol, with the two-selection instructions |
| PC-08 | `browser/demo-PC-08/03-review.png` | review shows Alice only |
| PC-08 | `browser/demo-PC-08/04-ballot-id-help-audit.png` | audit button found in the ballot ID help |
| PC-08 | `browser/demo-PC-08/05-audit-screen.png` | challenged ballot verified, meaning and ballot ID checked |
| PC-08 | `browser/demo-PC-08/06-unfilled-positions-dialog.png` | dialog at cast is "unfilled positions: Council seats 1 of 2" (the dialog alone) |
| PC-08 | `browser/demo-PC-08/07-receipt.png` | one stored ballot equal to the receipt (the tally is checked afterwards; a failure there discards it) |
| PC-08a | `browser/PC-08a-custom-order.png` | candidates listed Carol, Alice, Bob |
| PC-04c | `browser/PC-04c-cast-confirmation.png` | dialog at cast is the cast confirmation (the dialog alone) |

The two dialog screenshots capture only the dialog element, never the review of the ballot
being cast behind it. The second review's ballot ID is not logged; only the receipt's ID is.

The release audit screen prints the challenged (never cast) auditable ballot as JSON in
`.auditable-ballot-data` (`voting-portal/src/routes/AuditScreen.tsx:261-263`); the screenshot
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

`voter-ballot.resource` opens the release portal's ballot for a freshly imported event as its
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
exactly those stored candidate ids. The DOM carries no candidate id (`Candidate.tsx:165`, React
`useId`), so identity is checked in the decoded ballot. No companion casts, so none tallies. P11 adds a second election (School board, contest Board
seats for Dan and Eve) for the same voter. The voter opens City council by its title, and the
challenged ballot is verified against that election's own published ballot style.

Browser case count (dry run of this tree): `ballot-layout.robot` 50, `ballot-behaviour.robot` 21,
`cast-dialogs.robot` 8 and `matched-companions.robot` 4, so 83 portal cases. Across the battery
`--include lane-browser` selects 123 (admin 31, event 9, portal 83). Pull requests run all of them: the workflow's
default `browser_set=all` passes `--nightly`. Only 16 carry `pr`.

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
| P11a/P11b | `election.presentation.sort_order` with `event.presentation.elections_order=custom` | order of the election list (`.election-item .election-title`, `ui-essentials/src/components/SelectElection/SelectElection.tsx:310`) |
| P12a/P12b | `contest.description` without an English i18n description | contest description, or none |
| P13a/P13b | `contest.presentation.candidates_icon_checkbox_policy` | round icon on every candidate, or on none (`Candidate.tsx:401`) |
| P14a/P14b | `contest.presentation.columns` | computed `column-count` of `.candidates-singles-container` at 1280 px (`Question.tsx:95-103`, theme `lg` 1170) |
| P15a/P15b | `types_presentation.subtypes_presentation.sort_order` | subtype heading order (`AnswersList.tsx:180`) |
| P16a/P16b | `contest.presentation.shuffle_categories` | list headings over 8 visits: one configured order, or one set in at least 2 orders |
| P17a/P17b | `election.presentation.language_conf.default_language_code` | start screen description for an English reader (`StartScreen.tsx:73-78`) |
| P18a/P18b | `contest.presentation.max_selections_per_type` | the challenged ballot's per-type error |
| P19a/P19b | `contest.presentation.candidates_selection_policy` | marks left after clicking Alice then Bob |
| P20a/b/c | `election.presentation.contests_order` | contest order on the review (`ReviewScreen.tsx:932-933`) |
| P21a/P21b | `contest.presentation.shuffle_category_list` | candidate order of the north list over 8 visits |
| P22a/P22b | `types_presentation.name`, `subtypes_presentation.name` (no `name_i18n`) | list and subtype headings: the keys `north`, `south`, `incumbent` with or without a configured name (`AnswersList.tsx:166-176`, `translate.ts:14-23`) |
| S1a/S1b | `election.annotations.sequent.slates.mobile_candidate_lists` | at 390 px, each slate card's list toggle (`aria-expanded`) and list visibility (`SlateCandidateList.tsx:72-96`) |
| K1a/K1b | `voting_channels.kiosk` (event on; election on / off) | signing in at `login?kiosk` (client `voting-portal-kiosk`, `AuthContextProvider.tsx:173-215`): the kiosk election is Open, casts, and its stored cast vote carries `annotations.voting_channel` KIOSK; the withheld election is listed Closed with no vote button (`VotingAvailability.ts:27-32`) and, with no way to cast, stores nothing (the service's own channel check is not exercised) |
| S2 | slate `id`, `name` | each card's `data-slate-id` and `.slate-name` (`SlateChooser.tsx:350-375`); in a French-default election an English reader sees the French name of a slate with no English one (`ui-core services/slates.ts:13-31`); import refuses a slate with no name in its election's default language (`sequent-core slates/election.rs:85-112`), which `test_shared_fixtures.py` checks offline; choosing the slate selects its member |

The random orders (P16b, P20c, P21a) are unseeded in the release, so no single order is
asserted. P16b and P21a open the voting screen 8 times from the start screen and require the
same set every time and at least two different orders; with three items, 8 identical orders
have probability 6^-7. The review never shuffles contests (`sortContestList` is called without
`applyRandom`), so P20c asserts the set only and says so in its title; its evidence entry is
`read-back` (configured value, no behaviour asserted).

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
publication (`update-event-voting-status --voting-channel KIOSK`), which opens it in every
election (windmill `election_event_status.rs:247-254`); the portal and Keycloak kiosk URLs are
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

Review notes are read as the release `WarnBox` renders them (`ui-essentials WarnBox.tsx:101-106`,
from `InvalidErrorsList.tsx:245-275`): the visually hidden severity label (`.warn-box-severity`,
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
| BB8 | `election.presentation.cast_vote_gold_level` | both | sign-in again before the receipt |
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

Companion selectors (release/10.1): `.screen-title-text` and `.screen-description`
(`voting-portal/src/routes/StartScreen.tsx:150`, `:158`); `.security-confirmation-checkbox`
(`SecurityConfirmation.tsx:55`); `.voting-screen .back-button` (`VotingScreen.tsx:156`);
`.contest-title-text` and `.contest-description` (`Question.tsx:370`, `:461`);
`.candidates-top-blank-invalid` and `.candidates-bottom-blank-invalid` (`Question.tsx:529`,
`:629`); `.candidates-list-toggle` (with `aria-expanded`), `.candidates-list-title` and
`.candidates-list-checkbox` (`ui-essentials/src/components/CandidatesList/CandidatesList.tsx:198`,
`:220`, `:261`); `.candidates-subtype-title` (`AnswersList.tsx:229`). The portal reads these
fields from the published election snapshot and ballot style, not the live rows
(`voting-portal/src/services/PublishedBallots.ts:84-161`). A French case passes `lang=fr`,
which takes precedence over browser detection (`ui-core/src/services/i18n.ts:265`).

## Selectors (release/10.1)

| Selector | Source |
|---|---|
| `#kc-login`, `#structured-password`, `input[name=password]` | `keycloak-extensions/sequent-theme/.../sequent.voting-portal/login/login.ftl:177`; `.../login/resources/js/structured-credential.js:169` |
| `.election-item .click-to-vote-button` | `ui-essentials/src/components/SelectElection/SelectElection.tsx:306`, `:429` |
| `.start-voting-button` | `voting-portal/src/components/StartActions/StartActions.tsx:74` |
| `.demo-dialog` | `voting-portal/src/routes/StartScreen.tsx:270` |
| `.security-confirmation-checkbox input[type=checkbox]` | `voting-portal/src/components/SecurityConfirmation/SecurityConfirmation.tsx:55` |
| `.voting-screen .contest .candidate-item`, `.candidate-title`, `input.candidate-input` | `VotingScreen.tsx:654`; `voting-portal/src/components/Question/Question.tsx:361`; `ui-essentials/src/components/Candidate/Candidate.tsx:220`, `:230`, `:406` |
| `.voting-screen .next-button` | `VotingScreen.tsx:183` |
| `.ballot-validation-dialog .dialog-paper` | `VotingScreen.tsx:735`; `ui-essentials/src/components/Dialog/Dialog.tsx:183` |
| `.review-screen`, `.cast-ballot-button`, `.review-actions .actions-container .audit-button` | `ReviewScreen.tsx:967`, `:558`, `:537`, `:134` |
| `.hash-text`, `.hash-help-button` | `ui-essentials/src/components/BallotHash/BallotHash.tsx:176`, `:182` |
| `.review-ballot-id-help-dialog` | `ReviewScreen.tsx:982` |
| `.audit-ballot-dialog .ok-button`, `.confirm-cast-ballot-dialog .ok-button` | `ReviewScreen.tsx:180`, `:570`; `Dialog.tsx:264` |
| `.unfilled-contests-dialog`, `.unfilled-contest` | `voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx:54`, `:74` |
| `.audit-screen .download-auditable-ballot-button`, `.restart-voting-button`, `.auditable-ballot-data` | `AuditScreen.tsx:245`, `:96`, `:261` |
| `.confirmation-screen .ballot-id-value-desktop` | `voting-portal/src/routes/ConfirmationScreen.tsx:497`, `:606` |

## Execution record

Current status lives in the reports of each run, not here: the strict coverage job's
`coverage.md` and `coverage.json` (artifact `robot-election-10-1-coverage`) and the per-shard
reports (`robot-election-10-1-shard-*`). Evidence is recorded on the tracking issue, meta 11877, and
in the public evidence for the hosted run:
https://github.com/sequentech/meta/blob/41d2229be0dc24c165f860bf36c15c5ec67b2d3d/evidence/11877/release-10.1-configuration-battery/runs/65811a19c53f/README.md

Hosted run 48834953746 on 2026-12-11, at PR revision 65811a19c53f, release product 6b75861d0843:
the portal voter shard passed 33/33 and the portal layout shard 40/50. Every layout case and the
screenshot and download paths ran against the real portal on a complete stack. The ten that
failed were P6c, P9a, P14a, P15a, P18a, P18b, P20b, P20c, P22b and S1b.

Later corrections, confirmed by isolated QA runs on the same release product unless marked:

- The page-walk correction: after Next the walk waits for the review, a validation dialog or a
  page with other contests, instead of taking a visible Next as the next page. P9a, P14a, P15a,
  P20b, P20c and P22b passed with it, and so did S1b; S1b's earlier failure was not separately
  explained.
- The P18 fixture correction: the two-seat fixture no longer gives Alice a subtype the contest does
  not present, so the voting page lists her (`AnswersList.tsx:168-180`, `:202-208`, `:263-265`).
  The walk now fails when a named candidate is never offered or a mark is lost before Next. P18a,
  P18b and the radio control P19a passed with it.
- The P6c visibility correction, verified by unit tests and dry run only: P6c failed again
  because its single visibility sample found Alice's row still `visibility: hidden` while her
  list's toggle read aria-expanded true. The visible check now waits, up to the action timeout,
  for the candidate itself, and the hidden check is read once at a settled state (the candidate
  present, its list's toggle reading false).

Hosted run 48868607683 (attempt 2), at published revision 54d47e777b60: the portal layout shard
passed 49/50. P10b stopped at entry. A signed-in voter was on the ballot list, step 1, and the
portal showed "There was a problem fetching the data. Please try again later or contact support
for assistance." with no election card. P10a, P11a and P11b, run next to it, passed, and P10b
passed in the preceding hosted run. P10b imports its own event, as P10a does. The two differ only
in the imported sort order, so there is no edit after publication.

That message is the ballot list's FETCH_DATA error (`ElectionSelectionScreen.tsx:577-582`, shown
at `:655`). The page shows it when its data request fails with something other than a transport
error or a missing area claim. In the release this happens in three ways:

- The `GetVoterStatus` query returns a GraphQL error. Its `get_ballot_files_urls` action
  (harvest `routes/ballot_files.rs:22-55`) answers 500 when it cannot read the voter's
  publication rows or sign their storage addresses (`publication_files.rs:478-540`).
- A download of a publication file fails: no response, an HTTP error, unreadable JSON, or a
  scope mismatch (`PublishedBallots.ts:46-60`, `:86-99`). `useVoterContext.ts:111-113` reports
  any of these as one error that is not a transport error.
- The cast-vote query fails. A voter who has not voted does not send it.

In the same run, on another runner and stack, PC-07c in the portal voter shard (32/33) stopped
on the ballot list with the same message. Both cases import a fresh event, so each brings a new
Keycloak realm, and the voter signs in shortly after the import.

Before the voter enters, the harness waits for a generated, published ballot style; the release
publishes only after the publication's files are recorded (`ballot_publication.rs:420-428`). It
also waits for the election's stored online status to read OPEN. It does not wait for Hasura to
accept the new realm's tokens:

- Import adds the realm's keys to the shared JWKS document (`windmill services/jwks.rs:89-133`,
  called from `import_election_event.rs:1170`).
- Hasura verifies voter tokens against that document (`HASURA_GRAPHQL_JWT_SECRET` `jwk_url`,
  `.devcontainer/.env.development:99`). The hosted runs above served it with `max-age=30`; the
  shipped default `AWS_S3_JWKS_CACHE_POLICY` is now `max-age=1` (`.devcontainer/.env.development`).
- Until Hasura refetches the document, a token from the new realm is refused with the GraphQL
  error code `invalid-jwt` in an HTTP 2xx answer, so not as a transport error, and the ballot
  list shows this FETCH_DATA message.
- The API journeys already wait for that signal before using a voter token
  (`scripts/e2e/journeys/voting.py:58-75`, a `{ __typename }` probe that retries only on
  `invalid-jwt`). The browser sign-in does not.

Run 48868607683 captured no request-level cause for P10b or PC-07c. The entry diagnostic below
first reported one in the later hosted run 48881258745, at published revision 5ae641cf8eea, where
PC-05 stopped the same way and `GetVoterStatus` answered 2xx with a token-verification error.
Those logs did not record which verification condition occurred or its timing.

The cause was confirmed afterwards on an isolated run of PC-05's election with the published
binaries of 5ae641cf8eea. Hasura read the key document 30 s apart. An early, independent sign-in
within that election was refused before Hasura's next read and accepted right after it. The
Robot case itself, on that slower local host, reached sign-in after the refresh and passed. The
ballot list also keeps the error and does not retry: `useVoterContext` has a retry
(`useVoterContext.ts:43-59`), but the ballot list does not call it.

Entry diagnostic change (earlier): diagnostics only. There is no wait, reload or retry, and no assertion changes. The voter
keyword's entry wait ends in one of three outcomes:

- An election card appears: entry succeeds as before, whatever notice is shown beside it.
- `PRODUCT WARNING at entry`: no card, and the warning Alert shows the release's
  `electionSelectionScreen.errors.unableToFetchData` text in the voter's language, and a
  second look still finds no card. The case fails at once. The ballot list never leaves that state by itself: `useVoterContext` keeps
  the error and only an explicit `retry` clears it, which the ballot list never calls.
- `HARNESS TIMEOUT at entry`: neither of the above within the bounded wait. Any other notice is
  reported only at the bound.

Both failures list the ballot list's requests. Each GraphQL request is named by an allowlisted
operation (GetVoterStatus, GetCastVotes, GetSupportMaterials,
GetSupportMaterialsAcknowledgment; anything else is "other"). The record gives its HTTP status
class, whether the answer carried GraphQL errors (true, false or unknown), and their categories
mapped from an allowlist of `extensions.code` values (anything else is "other"). JSON file
downloads are listed by status class only. Collection is bounded to 20 requests. An answer
whose Content-Length exceeds 256 KiB is not read; without that header the answer is loaded and
parsed only within 256 KiB. Collection runs only during entry and is removed afterwards. Answers are read in the test process
only to compute these values. Variables, messages, data, addresses and tokens are never
recorded. The entry diagnostic was initially verified by unit tests and dry run, before hosted run
48881258745, where it then recorded PC-05's refusal.

Later configuration change: the shipped default cache policy of the shared key document is now
one second (`AWS_S3_JWKS_CACHE_POLICY=max-age=1`). It was verified on an isolated clean stack,
where PC-05 alone passed end to end.

Not yet observed: the page-reading scripts behind the failure reports (`browser_session.SHOWN`,
`BallotLayout.HIDDEN_BY`) have not run in a browser.
