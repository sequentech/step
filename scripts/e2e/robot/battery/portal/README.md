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

Each browser case: import its own election event (`BatteryElection`), set the five settings,
read them back from the published style, open online voting, sign in as its own voter in a
new browser context, check the listed order, the absence of a warning before review, the
review contents and the audit button's place, challenge one ballot and verify it outside the
portal with `battery_audit_ballot` (meaning, under-vote alert, ballot ID equal to the one on
the review screen, a copy with an altered opening failing verification, nothing stored),
start again, cast, check the dialog at cast, one stored ballot equal to the receipt, and the
tally (Alice 1, Bob 0, Carol 0). Each browser suite sets `Test Timeout 10 minutes`.

## Running

Core lane (needs only the `battery_audit_ballot` example binary, found through
`STEP_BALLOT_AUDIT_BIN`, `$STEP_E2E_BIN_DIR` or `.cache/battery-target/debug/examples`):

    python3 -m robot --pythonpath . --include lane-core scripts/e2e/robot/battery/portal
    python3 -m unittest scripts.e2e.robot.battery.portal.test_observations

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
| PC-08 | `browser/demo-PC-08/06-unfilled-positions-dialog.png` | dialog at cast is "unfilled positions: Council seats 1 of 2" |
| PC-08 | `browser/demo-PC-08/07-receipt.png` | one stored ballot equal to the receipt (the tally is checked afterwards; a failure there discards it) |
| PC-08a | `browser/PC-08a-custom-order.png` | candidates listed Carol, Alice, Bob |
| PC-04c | `browser/PC-04c-cast-confirmation.png` | dialog at cast is the cast confirmation |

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
