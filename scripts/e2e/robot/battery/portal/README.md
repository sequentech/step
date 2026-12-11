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
| `review-refusals.robot` | `lane-core expected-refusal layer:expected-refusal` | unknown policy, order, placement and non-boolean confirmation refused at publication |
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

Forty-three `lane-browser companion` cases, each with its own event and voter, observe ballot
presentation fields that other families only read back. The voter's choice stays fixed (Alice
for Council seats, plus Dan where a second contest exists). Each case requires that the review
lists exactly that choice and that the challenged ballot, opened outside the portal, selects
exactly those stored candidate ids. The DOM carries no candidate id (`Candidate.tsx:165`, React
`useId`), so identity is checked in the decoded ballot. No companion casts, so none tallies. P11 adds a second election (School board, contest Board
seats for Dan and Eve) for the same voter. The voter opens City council by its title, and the
challenged ballot is verified against that election's own published ballot style.

Browser case count: `ballot-layout.robot` 43, `ballot-behaviour.robot` 8, `cast-dialogs.robot` 8
and `matched-companions.robot` 4, so 63 portal cases. Across the battery `--include lane-browser`
selects 103 (admin 31, event 9, portal 63). Pull requests run all of them: the workflow's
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

The random orders (P16b, P20c, P21a) are unseeded in the release, so no single order is
asserted. P16b and P21a open the voting screen 8 times from the start screen and require the
same set every time and at least two different orders; with three items, 8 identical orders
have probability 6^-7. The review never shuffles contests (`sortContestList` is called without
`applyRandom`), so P20c asserts the set only.

Not shown by the voting portal, recorded as `unreachable` in `evidence.json` with the source line:
`types_presentation.name` and `subtypes_presentation.name` (replaced by the key,
`AnswersList.tsx:168-175`), and `contest.presentation.show_points` (read only by the standalone
ballot verifier). P8, event branding, belongs to the contracts stream.

## Ballot behaviour (`ballot-behaviour.robot`)

Each case is one event whose elections differ only in the setting under test (`a council
election "<title>" whose contest setting "<path>" is <value>`); one import, key ceremony and
publication serve every value, and one voter visits the elections in turn from the election
list. The voter marks only what the screen offers, presses Next, and the case compares what Next
led to (`the review`, `a warning "<title>" the voter may continue past`, `a refusal "<title>"`),
the review's notes, and the challenged ballot decoded by `battery_audit_ballot` (selected stored
candidate ids, ranks, flags, error and alert keys, write-ins). BB8 casts for real and compares
the receipts with the stored ballots.

| Case | Setting | Values | Where the value changes the ballot |
|---|---|---|---|
| BB1 | `contest.presentation.blank_vote_policy` | all four | dialog at Next, review note, decoded alert |
| BB2 | `contest.presentation.invalid_vote_policy` | all five | under `allowed-with-exclusive-explicit` marking Alice clears the invalid mark: the same clicks decode as valid instead of explicitly invalid |
| BB3 | `election.presentation.blank_ballots_policy`, `decline_to_vote_policy` (packed contests) | enabled, disabled | the whole-ballot blank mark in the decode; the decline control |
| BB4 | `contest.presentation.allow_writeins` | true, false | write-in field; decoded text `ZOE PARK` for "Zoë Park" |
| BB5 | `duplicated_rank_policy`, `preference_gaps_policy` | both values each | warning or refusal at Next; decoded ranks and error keys |
| BB6 | `contest.presentation.over_vote_policy` | all four | third mark kept or not made; warning or refusal; decoded selection |
| BB7 | `contest.presentation.enable_checkable_lists` | `allow-selecting-lists`, `disabled` | candidate and list checkboxes |
| BB8 | `election.presentation.cast_vote_gold_level` | both | sign-in again before the receipt |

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

## Assumptions not yet seen in a run

Only the dry run, the unit tests and the core lane have run; the browser lane has not met
the real portal yet. At risk: the portal's cross-origin reads from MinIO and Hasura (no CORS
override in the compose files, so their allow-all defaults are assumed); "start again"
landing on the start screen rather than the election list (handled either way); the event
realm's login form fields; the Playwright download and screenshot calls over `run-server`
(checked against a local page, not the portal); the driver image's Python being 3.11.
