<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Admin form lane

A real administrator changes settings through the release admin portal's own forms in a real
browser. Each case imports its own synthetic election event, signs in at the portal's root, reaches
the event, election, contest, candidate or area form through the sidebar's event search and tree
(tenant settings through the Settings menu entry), changes one value with the form's control
(select, switch or text), saves, leaves the form and opens it again the same way, and reads the
control. Leaving is known by the navigation to the Election Events list route and by the edited form's
own DOM node being disconnected, not by a toolbar going: the release list sends the administrator on
to the newest event at once (`resources/ElectionEvent/ElectionEventList.tsx:67-73`), whose editor
draws a toolbar again. A save is complete once its mutation answers and the portal has settled: the
saved form refreshes every query (`resources/ElectionEvent/EditElectionEventData.tsx:105-112`) and the
event editor navigates again when its record changes (`ElectionEventTabs.tsx:276-281`), so leaving
while that refresh still answers lets the editor's navigation supersede the administrator's and the
edited form stays. The case leaves only after two animation frames pass with no GraphQL request open
and no route change; if the form still does not go, the failure says what the page showed (route,
tab, dialogs and alerts; tokens and credentials are masked by step-robot's `libraries/journeys/diagnostics.rs`, then
identifiers, addresses and long numbers, before any text is cut). On the way back the
portal must read the record from the server again. It then reads the stored record and, where the
release ballot style carries the value, publishes with step-cli and reads the published ballot style.
Evidence layer: `admin-authoring`.

After sign-in the page is never loaded by address. Observed in the real runs: the sign-in from the
portal's root came back to the portal, and loading a deep route (an edit page) by address after sign-in
ended on a Keycloak page that refused the redirect; with the portal's own links only, the forms open.
Why the deep route was refused is not established. On a page load the portal starts Keycloak with
`login-required` and no `redirectUri` (`providers/AuthContextProvider.tsx:386-394`), so the current
address is sent as `redirect_uri`. The checked-in tenant realm's `admin-portal` client registers `/*`
relative to its rootUrl `http://127.0.0.1:3002/` and the absolute `http://localhost:3002/*`
(`.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json:3154`, `:3161-3164`);
the realm of the run's tenant was not inspected.

Lane `lane-browser`; tag `pr` marks the small pull-request subset, `nightly` the rest. The browser,
its session handling and screenshot rules are step-robot's shared browser session
(`packages/step-robot/src/browser/session.rs`, `src/libraries/observations.rs`). The admin portal is served by the portal
stream's overlay (`.devcontainer/docker-compose-robot-portal.yml`) at `ADMIN_PORTAL_URL`.

In the first real runs the sign-in at the root passed and every case stopped when it loaded a form
by address. The sidebar navigation below then ran in hosted run 48834953746 on 2026-12-11 (PR
revision 65811a19c53f, release product 6b75861d0843): by its console, 38 of the 40 cases of the
browser admin and event shard passed; the two that failed, random election order and skipping the
election list turned off, timed out waiting for the form, and that shard's report was not
published. Both passed in an isolated QA run on the same release product after the form-save
correction (leave a form only after the portal settles from the save). Every selector below is
taken from the release/10.1 source the battery was first written against. Current status lives in
each run's coverage artifact (`robot-election-10-1-coverage`) and shard reports
(`robot-election-10-1-shard-*`), not here.

## Selectors and their release source

Paths are under `packages/admin-portal/src/` unless noted; react-admin is `ra-ui-materialui` 5.14.1
and MUI is `@mui/material` 7.3.2 (versions from `packages/yarn.lock`).

| What | Selector or action | Source |
|---|---|---|
| Sign-in page | `#kc-login`, `input[name=username]`, `input[name=password]` | step-robot's browser session, `keycloak_login` |
| Email code step | `#kc-message-code-login-form`, first `.otp-input`, `#kc-form-submit` | `packages/keycloak-extensions/message-otp-authenticator/src/main/resources/theme-resources/templates/message-otp.login.ftl:17`, `:35`, `:47` |
| Code value | the authenticator's test mode, switched on for the sign-in only and restored | as the stack bootstrap enrolls the administrator: `enroll_mfa` in step-robot's `src/tools/bootstrap.rs` (`step-robot bootstrap`) |
| Portal loaded | `#root .layout` | `public/index.html:142`; `ra-ui-materialui/src/layout/Layout.tsx:50` |
| Sidebar | `.RaSidebar-paper` | `components/menu/CustomSidebar.tsx:42-46` |
| Event search | the sidebar text field labelled `Search`, filled with the event's English name; the tree keeps an event whose name matches, with its whole subtree | `components/menu/items/ElectionEvents.tsx:705-711`, filter `:192-213`, names `:466-508`; label `translations/en.ts:1796` |
| Tree links | `a[href="/<resource>/<id>"]` for the event, then its election, contest and candidate, each shown once its parent's page is open | `components/menu/items/election-events/TreeMenu.tsx:527-537`; levels `ElectionEvents.tsx:133-138` |
| Settings menu | `a[href="/settings"]`; leaving the settings uses `a[href="/sequent_backend_election_event"]` | `components/CustomMenu.tsx:179-185`; `ElectionEvents.tsx:687-690` |
| Event Data tab | tab named `Data` | `resources/ElectionEvent/ElectionEventTabs.tsx:389`; `translations/en.ts:838`; MUI tabs `components/Tabs.tsx:81-86` |
| Event Areas tab | tab named `Areas` | `resources/ElectionEvent/ElectionEventTabs.tsx:412` |
| Election Data tab | tab named `Data` | `resources/Election/ElectionTabs.tsx:235` |
| Contest and candidate forms | the only (default) `Data` tab | `resources/Contest/ContestTabs.tsx:27`; `resources/Candidate/CandidateTabs.tsx:34` |
| Area form | `.edit-area-icon` in the Areas list, then the edit drawer (`.MuiDrawer-paper`) | `resources/Area/ListArea.tsx:228`, `:321-329`; inputs `resources/Area/FormContent.tsx:169-170` |
| Collapsed sections | the control's ancestor `.MuiAccordion-root`, expanded through its `.MuiAccordionSummary-root` when `aria-expanded` is not `true` | e.g. `resources/ElectionEvent/EditElectionEventDataForm.tsx:1324-1343` |
| Select control | `form div.MuiFormControl-root:has(input[name="<source>"]):not(:has(div.MuiFormControl-root input[name="<source>"])) [role="combobox"]` (inside `.MuiDrawer-paper form` for the area), exactly one match or the case fails naming the count. The innermost FormControl holding the hidden input is taken; the event, election and contest forms wrap no select in another FormControl (no `FormControl` in `EditElectionEventDataForm.tsx`, `Election/ElectionDataForm.tsx`, `Contest/EditContestDataForm.tsx`), so it is the select's own. This is the shape measured on the real contest form (one match). It is the same element the earlier `ra-input-<source>` class locator found (which passed for the contest and election selects in an earlier isolated QA run): react-admin puts that class on MUI's `TextField`, whose root is the `FormControl` carrying `MuiFormControl-root` (`@mui/material/TextField/TextField.js:42`, `:177`; `FormControl/FormControl.js:29-31`, `:225`), and that root holds the hidden `input[name="<source>"]`. The locator is evaluated from the page, not inside a form locator. The combobox has no `mui-component-select-<source>` id because react-admin hands MUI its own input id | `ra-ui-materialui/src/input/SelectInput.tsx:316-320` (MUI `TextField`); id `ra-core/src/form/useInput.ts:48`, `:137`; `@mui/material/Select/Select.js:136-138`, `Select/SelectInput.js:432`, role `:455`, hidden input `:481-490` (MUI 7.3.2) |
| Select option | `[id="menu-<source>"] li[role=option][data-value="<value>"]` | `@mui/material/Select/SelectInput.js:386-390`, `:500`; choice ids are the enum values, e.g. `resources/Contest/EditContestDataForm.tsx:395-400` |
| Select value | hidden `input[name="<source>"]` | `@mui/material/Select/SelectInput.js:481-490` |
| Switch | clicked through its label, `form label:has(input[name="<source>"])` (MUI `FormControlLabel` around the switch), without forcing, so Playwright waits for the opening section; the state is read from `input[name="<source>"]` and must reach the wanted value before Save, or the case fails saying the form did not let the administrator change it. The release renders no condition on these switches (`Candidate/CandidateDataForm.tsx:437-452`; `disabled` only from `disabled`/`readOnly` props, none given). An earlier forced `set_checked` left the category-list switch unchanged in a real run | `ra-ui-materialui/src/input/BooleanInput.tsx:75-104` |
| Text | `input[name="<source>"]` or `textarea[name="<source>"]` | `ra-ui-materialui/src/input/TextInput.tsx:72` |
| Tenant settings | `/settings/`, tab named `Look & Feel`, `Integrations` or `LANGUAGES` | `screens/SettingsScreen.tsx:57-108`; `translations/en.ts` `electionTypeScreen.tabs` |
| Language switches | the n-th `input.MuiSwitch-input` on the Languages tab, n from the order en, es, cat, fr, tl, gl, nl, eu; a toggle saves at once | `resources/Settings/SettingsLanguages.tsx:38`, `:155-160`; order `services/i18n.ts:39-48` through `ui-core/src/services/i18n.ts:242` |
| Save | first button in the form's toolbar, `form [role="toolbar"] button`; done when the portal's GraphQL mutation answers without errors. react-admin's toolbar has no `RaToolbar-root` class: it is styled with a name and no slot, so it carries `role="toolbar"` and `RaToolbar-desktopToolbar` | `ra-ui-materialui` 5.14.1 `src/form/Toolbar.tsx:60-90`, `:107-110`; event `EditElectionEventDataForm.tsx:1212-1221`, election `Election/ElectionDataForm.tsx:618-629`, contest `Contest/EditContestDataForm.tsx:653`, candidate `Candidate/CandidateDataForm.tsx:378`, area `Area/FormContent.tsx:158-161`, settings `Settings/SettingsLookAndFeel.tsx:92-100`, `Settings/SettingsIntegrations.tsx:96-104` |

## Leaving a form and opening it again

The case leaves through the sidebar's Election Events entry and waits until the edited form's toolbar
(or the language switches) is gone. It then opens the form again through the same navigation while
waiting for a GraphQL query, not a mutation, that names the record's table and id: react-admin reads
the record again when the form mounts (the portal sets no query cache time, `App.tsx`; `useEditController`
in the settings screens, `EditBase` in the record forms), so the value read from the form afterwards is
the server's. The stored and published read-backs stay the pass criteria. A sidebar click waits for the
record's route, which may carry a tab segment after it.

## Selectors inside a scope

A selector Playwright evaluates inside another element (`locator.locator(...)`, `filter(has=...)`) is
relative to that element, so it never starts with the scope element itself: the edited form is
`form` filtered by `[role="toolbar"]` (not `form [role="toolbar"]`, which would need a form inside the
form), and must be exactly one. Selectors evaluated from the page (`SAVE`, the select locator) keep their
leading `form`. `SCOPED` in step-robot's `libraries/admin_portal.rs` lists the scoped ones and a unit test checks the rule.

## Who is offered Save

The portal reads permissions from the token's `x-hasura-allowed-roles`
(`providers/AuthContextProvider.tsx:542-565`), which the tenant realm fills with the user's realm roles,
group roles included (`admin-portal` client mapper, tenant realm template
`.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json:3266-3275`). The stack's
administrator (`ADMIN_PORTAL_TEST_USERNAME=admin`, `.devcontainer/.env.development:204`) is in the group
`/admin` (template `:2826-2827`), whose roles include every permission below. When a form draws its
toolbar without a Save button the case fails and names the missing permission.

| Form | Save shown only with | Release check | `/admin` group role (template line) |
|---|---|---|---|
| Event Data | `election-event-write` (or realm attribute read and write) | `EditElectionEventDataForm.tsx:256-260`, `:281`, `:1214` | `:2421` |
| Election Data | `election-write` | `Election/ElectionDataForm.tsx:138-142`, `:620` | `:2505` |
| Contest Data | `contest-write` | `Contest/EditContestDataForm.tsx:308`, `:653` | `:2569` |
| Candidate Data | `contest-write` (not `candidate-write`) | `Candidate/CandidateDataForm.tsx:95`, `:378` | `:2569` |
| Area (edit icon in the Areas list) | `area-write` | `Area/useAreaPermissions.tsx:18`; `Area/ListArea.tsx:228-230` | `:2447` |
| Settings screen and its Save | `tenant-write` and `settings-menu` | `screens/SettingsScreen.tsx:32-37`; `Settings/SettingsLookAndFeel.tsx:26`, `:94` | `:2461`, `:2482` |

## Widgets, where they live, and what a real run has shown

Every collapsed section is opened through its own header before the control is used (an MUI accordion
keeps its collapsed content mounted, `@mui/material/Accordion/Accordion.js:242-248`).

| Field | Release component | Section (collapsed unless noted) | Locator | Real run |
|---|---|---|---|---|
| event `presentation.elections_order`, `presentation.show_cast_vote_logs` | `SelectInput` | ballot style, `EditElectionEventDataForm.tsx:1326`, inputs `:1355-1364` | select | not yet |
| event `presentation.skip_election_list` | `BooleanInput` | ballot style, `:1345-1348` | switch | not yet |
| event `presentation.logo_url` | `TextInput` | ballot style, `:1393-1396` | text | saved, reopened and stored (an earlier isolated QA run) |
| election `presentation.audit_button_cfg` | `SelectInput` | design, `Election/ElectionDataForm.tsx:723`, input `:740-741` | select | not yet |
| election `presentation.cast_vote_confirm` | `BooleanInput` | advanced, `:829`, input `:848-849` | switch | not yet |
| contest `presentation.under_vote_policy`, `presentation.candidates_order` | `SelectInput` | design, `Contest/EditContestDataForm.tsx:727`, inputs `:774`, `:848` | select | under-vote reached the form; the old id locator never matched (an earlier isolated QA run) |
| candidate `type` | `TextInput` | type, `Candidate/CandidateDataForm.tsx:414`, input `:431-432` | text | saved, reopened and stored (an earlier isolated QA run) |
| candidate `presentation.is_category_list` | `BooleanInput` | type, `:445-446` | switch | not yet |
| area `description` | `TextInput` | edit drawer, no sections, `Area/FormContent.tsx:170` | text in the drawer | not yet |
| tenant `annotations.logo_url`, `annotations.css`, `settings.help_links` | `TextInput` | Look & Feel tab, no sections, `SettingsLookAndFeel.tsx:106-125` | text | not yet |
| tenant `settings.gapi_key`, `settings.gapi_email` | `TextInput` | Integrations tab, `SettingsIntegrations.tsx:111-121` | text | not yet |
| tenant languages | MUI `Switch` (not a react-admin input; saves on toggle) | Languages tab, `SettingsLanguages.tsx:155-160` | n-th `input.MuiSwitch-input`, clicked without forcing; its state must change | not yet |

## Fields driven through a form

| Scope | Field | Values | Form source |
|---|---|---|---|
| `event.presentation` | `elections_order` | random, custom, alphabetical | `EditElectionEventDataForm.tsx:1356` |
| `event.presentation` | `show_cast_vote_logs` | show-logs-tab, hide-logs-tab | `EditElectionEventDataForm.tsx:1361` |
| `event.presentation` | `skip_election_list` | on, off | `EditElectionEventDataForm.tsx:1347` |
| `event.presentation` | `logo_url` | an address | `EditElectionEventDataForm.tsx:1395` |
| `election.presentation` | `cast_vote_confirm` | on, off | `Election/ElectionDataForm.tsx:849` |
| `election.presentation` | `audit_button_cfg` | show, not-show, show-in-help | `Election/ElectionDataForm.tsx:741` |
| `contest.presentation` | `under_vote_policy` | allowed, warn, warn-only-in-review, warn-and-alert, warn-and-confirm-in-review | `Contest/EditContestDataForm.tsx:848` |
| `contest.presentation` | `candidates_order` | random, custom, alphabetical | `Contest/EditContestDataForm.tsx:774` |
| `candidate` | `type` | a text | `Candidate/CandidateDataForm.tsx:432` |
| `candidate.presentation` | `is_category_list` | on, off | `Candidate/CandidateDataForm.tsx:446` |
| `area` | `description` | a text (stored only: the release ballot style has no area description) | `Area/FormContent.tsx:170` |

| `tenant.theme` | `logo_url`, `css` | a text each | `resources/Settings/SettingsLookAndFeel.tsx:106-118` |
| `tenant.settings` | `help_links` | a JSON list (stored row only: the form re-renders it from its own state) | `SettingsLookAndFeel.tsx:119-125` |
| `tenant.settings` | `gapi_key`, `gapi_email` | a JSON object, an address (stored row only: the screen clears its inputs after saving) | `resources/Settings/SettingsIntegrations.tsx:111-121`, cleared at `:84-88` |
| `tenant.settings` | `language_conf` | French turned on | `resources/Settings/SettingsLanguages.tsx:155-160` |

The tenant's `sms` and `mail` switches are always disabled on release (`SettingsTemplates.tsx:80-82`) and
`schedules` / `schedulesIds` have no release screen; those rows, and `i18n` (its Localization drawer is not
driven here), keep the persistence contract in `../event/tenant.robot`.

Fields with no 10.1 form binding keep their import and publication contract cases elsewhere in the
battery and are not relabelled here.

## Artifacts

Three screenshots of a saved field after the form is opened again
(`admin-screenshots/event-logo-saved.png`, `tenant-logo-saved.png`, `candidate-type-saved.png`).
Each shows only the control the case changed, with its label: the field's innermost MUI
FormControl, or a switch's label. The app bar stays drawn at the top while the page scrolls
(`CustomLayout.tsx`, `position: sticky`), so a capture of a whole form could draw it over the
fields; an earlier run did, with the account greeting in the picture. Before the capture the control
is scrolled with the mouse wheel until its box no longer meets the app bar's box, and the
capture is refused if it still does. The app bar's actions (account menu, version, language,
`Header.tsx` `.header-actions`) are also given to Playwright as a screenshot mask, which paints
over them in the image only. A screenshot is refused on any Keycloak page, with a
password field on screen, or with authentication parameters in the address. No credential, code,
token or field value from the sign-in is logged.
