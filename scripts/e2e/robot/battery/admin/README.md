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
control. It then reads the stored record and, where the
release ballot style carries the value, publishes with step-cli and reads the published ballot style.
Evidence layer: `admin-authoring`.

After sign-in the page is never loaded by address. A page load runs the portal's Keycloak start
with `login-required` and no `redirectUri` (`providers/AuthContextProvider.tsx:386-394`), so
keycloak-js sends the current address as `redirect_uri`. At the root that address is accepted (the
sign-in passed in the first real runs); a deep route was refused, so the cases move only with the
portal's own links. The tenant realm's `admin-portal` client registers `/*` relative to its rootUrl
`http://127.0.0.1:3002/` and the absolute `http://localhost:3002/*`
(`.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json:3154`, `:3161-3164`);
`.devcontainer/docker-compose-robot-portal.yml:8-10` describes the admin portal as
`http://localhost:3002`, which is what `ADMIN_PORTAL_URL` should hold.

Lane `lane-browser`; tag `pr` marks the small pull-request subset, `nightly` the rest. The browser,
its session handling and screenshot rules come from `../portal/browser_session.py` and
`../portal/observations.py` (imported, not changed). The admin portal is served by the portal
stream's overlay (`.devcontainer/docker-compose-robot-portal.yml`) at `ADMIN_PORTAL_URL`.

In the first real runs the sign-in at the root passed and every case stopped when it loaded a form
by address. The sidebar navigation below has been checked with `robot --dryrun` and the unit checks
in `test_admin_portal.py` only. Every selector below is taken from the release source (commit
6b25e68); the next real run confirms or corrects it.

## Selectors and their release source

Paths are under `packages/admin-portal/src/` unless noted; react-admin is `ra-ui-materialui` 5.14.1
and MUI is `@mui/material` 7.3.2 (versions from `packages/yarn.lock`).

| What | Selector or action | Source |
|---|---|---|
| Sign-in page | `#kc-login`, `input[name=username]`, `input[name=password]` | `../portal/browser_session.py` `keycloak_login` |
| Email code step | `#kc-message-code-login-form`, first `.otp-input`, `#kc-form-submit` | `packages/keycloak-extensions/message-otp-authenticator/src/main/resources/theme-resources/templates/message-otp.login.ftl:17`, `:35`, `:47` |
| Code value | the authenticator's test mode, switched on for the sign-in only and restored | as the stack bootstrap enrolls the administrator: `scripts/e2e/journeys/bootstrap.py:109-163` |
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
| Select control | `[id="mui-component-select-<source>"]` | `@mui/material/Select/SelectInput.js:432`, `:474` (its `name` is the react-admin source, spread from the field at `ra-ui-materialui/src/input/SelectInput.tsx:319`) |
| Select option | `[id="menu-<source>"] li[role=option][data-value="<value>"]` | `@mui/material/Select/SelectInput.js:386-390`, `:500`; choice ids are the enum values, e.g. `resources/Contest/EditContestDataForm.tsx:395-400` |
| Select value | hidden `input[name="<source>"]` | `@mui/material/Select/SelectInput.js:481-490` |
| Switch | `input[name="<source>"]` (checked state) | `ra-ui-materialui/src/input/BooleanInput.tsx:84-89` |
| Text | `input[name="<source>"]` or `textarea[name="<source>"]` | `ra-ui-materialui/src/input/TextInput.tsx:72` |
| Tenant settings | `/settings/`, tab named `Look & Feel`, `Integrations` or `LANGUAGES` | `screens/SettingsScreen.tsx:57-108`; `translations/en.ts` `electionTypeScreen.tabs` |
| Language switches | the n-th `input.MuiSwitch-input` on the Languages tab, n from the order en, es, cat, fr, tl, gl, nl, eu; a toggle saves at once | `resources/Settings/SettingsLanguages.tsx:38`, `:155-160`; order `services/i18n.ts:39-48` through `ui-core/src/services/i18n.ts:242` |
| Save | first button in `.RaToolbar-root`; done when the portal's GraphQL mutation answers without errors | `ra-ui-materialui/src/form/Toolbar.tsx:99`; event `EditElectionEventDataForm.tsx:1213-1219`, election `Election/ElectionDataForm.tsx:619-627`, contest `Contest/EditContestDataForm.tsx:653`, candidate `Candidate/CandidateDataForm.tsx:378`, area `Area/FormContent.tsx:158-161` |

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

Two screenshots of saved forms (`admin-screenshots/event-logo-saved.png`,
`admin-screenshots/candidate-type-saved.png`). A screenshot is refused on any Keycloak page, with a
password field on screen, or with authentication parameters in the address. No credential, code,
token or field value from the sign-in is logged.
