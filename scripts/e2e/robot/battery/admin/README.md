<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Admin form lane

A real administrator changes settings through the OVCS admin portal's own forms in a real browser.
Each case imports its own synthetic election event, signs in at the portal's root, reaches the event,
election, contest, candidate or area form through the sidebar's event search and tree (tenant settings
through the Settings menu entry), changes one or several values with the controls the form binds to
them, and checks the result against the stored record. Successful edits reopen the saved form and,
where relevant, publish with step-cli and check the published ballot style. Integrations clears
its inputs, so the email case checks the address before saving, the empty input on reopening and
the address in tenant settings. The election label case checks a refusal. The administrator has
permission to edit the field but holds no labels to assign. Hasura rejects the save and the label
stays null. This counts as `expected-refusal`, separate from successful `admin-authoring` cases.

Lane `lane-browser`; tag `pr` marks the small pull-request subset, `nightly` the rest. The browser,
its session handling and screenshot rules are step-robot's shared browser session
(`packages/step-robot/src/browser/session.rs`, `src/libraries/observations.rs`). The admin portal is served by the portal
stream's overlay at `ADMIN_PORTAL_URL`. After sign-in the page is never loaded by address: the
portal starts Keycloak with `login-required` and the current address as `redirect_uri`
(`providers/AuthContextProvider.tsx`), and only the portal's own links are followed.

The selectors below are taken from the OVCS source. The same stories run on release-10.1: a case
whose control exists only on OVCS (event policies, time zones, candidate layout, the area
autocompletes) is tagged `product:ovcs`, and the 10.1-only `settings.gapi_key` case is tagged
`product:release-10.1`; every other selector was checked in the release-10.1 admin portal source.
None of the OVCS-only controls has run in a real browser yet; the first browser run of this
directory is the live check.

## Selectors and their OVCS source

Paths are under `packages/admin-portal/src/` unless noted.

| What | Selector or action | Source |
|---|---|---|
| Sign-in page | `#kc-login`, `input[name=username]`, `input[name=password]` | step-robot's browser session, `keycloak_login` |
| Email code step | `#kc-message-code-login-form`, first `.otp-input`, `#kc-form-submit` | `packages/keycloak-extensions/message-otp-authenticator/src/main/resources/theme-resources/templates/message-otp.login.ftl:102`, `:122`, `:134` |
| Event search | sidebar text field labelled `Search` (`sideMenu.search`), filled with the event's English name; the filter is debounced | `components/menu/items/ElectionEvents.tsx:680-690`, `:741`; `translations/en.ts` `sideMenu.search` |
| Tree links | `a[href="/<resource>/<id>"]` for the event, then its election, contest and candidate | `components/menu/items/election-events/TreeMenu.tsx:556-569` |
| Settings menu | `a[href="/settings"]`; leaving uses `a[href="/sequent_backend_election_event"]` | `components/CustomMenu.tsx:218-224`; `components/menu/items/ElectionEvents.tsx:716` |
| Event and election Data tab | tab named `Data` (`electionEventScreen.tabs.data`, `electionScreen.tabs.data`) | `resources/ElectionEvent/ElectionEventTabs.tsx:437-441`; the editor opens only while the event is not locked down (`useElectionEventDataMode.ts`) |
| Event Areas tab | tab named `Areas` | `resources/ElectionEvent/ElectionEventTabs.tsx:477` |
| Contest and candidate forms | the only `Data` tab | `resources/Contest/ContestTabs.tsx:29`; `resources/Candidate/CandidateTabs.tsx:36` |
| Area form | `.edit-area-icon` in the Areas list, then the edit drawer (`.MuiDrawer-paper`) | `resources/Area/ListArea.tsx:234-238`; inputs `resources/Area/FormContent.tsx:199-200` |
| Collapsed sections | the control's ancestor `.MuiAccordion-root`, expanded through its summary; a section that mounts its content only while open (Privacy, `EditElectionEventDataForm.tsx:1839-1841`) and the time zone and lifecycle controls (no react-admin input to find first) are opened by their header text with `the administrator opens the "<title>" section` | headers: `lifecycle.settings.accordion` "Language, Date and Time", `lifecycle.policies.accordion` "Voting lifecycle", `ballotPrivacy.settings.title` "Privacy" |
| Select control | the combobox of the innermost MUI FormControl holding the hidden `input[name="<source>"]`, exactly one | react-admin `SelectInput` (MUI `TextField`) |
| Select option | `[id="menu-<source>"] li[role=option][data-value="<value>"]`; choice ids are the enum values (`EditElectionEventDataForm.tsx:862-1043`, `Election/ElectionDataForm.tsx:478-575`, `Contest/EditContestDataForm.tsx:377-420`) | MUI `SelectInput` |
| Switch | clicked through `form label:has(input[name="<source>"])`, state read from the input | react-admin `BooleanInput` |
| Radio | `input[type=radio][name="<source>"][value="<value>"]` (react-admin `RadioButtonGroupInput`; `components/election-event/PrivacySettings.tsx:36-46`); an unnamed group by its label element, `[role=radiogroup][aria-labelledby="<id>"]` (`components/timezones/EventTimeZoneSettings.tsx:181-197` `event-log-time-zone`; `components/election-event/VotingLifecycleSettings.tsx:149-156`, `:203-212` `lifecycle-initialization-scope`, `lifecycle-unsigned-close`) | |
| Time zone picker | the Autocomplete input labelled by its field label; the zone's city is typed, the exact city ranks first and is highlighted, Enter takes it | `components/timezones/TimeZonePicker.tsx`; ranking `packages/ui-core/src/services/timeZones.ts:643-684` |
| Text | `input[name="<source>"]` or `textarea[name="<source>"]` | react-admin `TextInput` |
| Reference autocomplete | `input[id="<source>"]` in the form, typed, then the option with the exact name (`get_by_role("option")`); an array autocomplete's values are its `.MuiChip-label` chips | react-admin `AutocompleteInput` / `AutocompleteArrayInput`; `components/area/SelectArea.tsx:31-56`, `Area/FormContent.tsx:202-224` |
| Named area | `tr:has(.area-name:text-is("<name>")) .edit-area-icon` | `Area/ListArea.tsx:236`, `:311` |
| Date and time | the page's time zone is pinned through Chromium's `Emulation.setTimezoneOverride` before the form opens; the shown local time and the stored instant are computed for that zone | `services/BallotReceipts.ts:37-38` |
| Tenant settings | `/settings/`, tab `Look & Feel`, `Integrations` or `LANGUAGES` (`electionTypeScreen.tabs.*`) | `screens/SettingsScreen.tsx:93-109` |
| Language switches | the n-th `input.MuiSwitch-input` on the Languages tab, n from the order en, es, cat, fr, tl, gl, nl, eu; a toggle saves at once | `resources/Settings/SettingsLanguages.tsx:164-176`; order `services/i18n.ts:24-31` |
| Languages tab selects | plain MUI Selects found by role and label ("Default Language", "Language Detection Policy"); their value is read from the MUI native input next to the combobox; a choice saves at once | `resources/Settings/SettingsLanguages.tsx:72-110`, `:177-212` |
| Save | first button in the form's toolbar, `form [role="toolbar"] button`; done when the GraphQL mutation that writes the edited record answers without errors (`update_<table>`, the area's `upsert_area`), then once no GraphQL request is open | `AdminPortal` `WRITES`; the event form sends custom URL, voter authentication, realm attribute and results website mutations before its update (`EditElectionEventDataForm.tsx:1400-1456`) and the lifecycle policies after it (`:1358-1391`) |

## Who is offered Save

The portal reads permissions from the token's `x-hasura-allowed-roles`. The stack's administrator is
in the tenant realm group `/admin` (`.devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json`),
whose roles, composites included, hold every permission below. When a form draws its toolbar without
a Save button the case fails and names the missing permission.

| Form | Save shown only with | OVCS check |
|---|---|---|
| Event Data | `election-event-write` (or realm attribute read and write) | `EditElectionEventDataForm.tsx:362-382`, `:1497-1506` |
| Election Data | `election-write` | `Election/ElectionDataForm.tsx:138-142`, `:622` |
| Contest Data | `contest-write` | `Contest/EditContestDataForm.tsx:311`, `:664` |
| Candidate Data | `candidate-write` (release-10.1: `contest-write`, see `save_permission`) | `Candidate/CandidateDataForm.tsx:95-99`, `:382` |
| Area (edit icon in the Areas list) | `area-write` | `Area/useAreaPermissions.tsx:18`; `Area/ListArea.tsx:234-238` |
| Settings screen and its Save | `settings-menu` and `tenant-write` | `services/settingsAccess.ts:20-26`; `Settings/SettingsLookAndFeel.tsx:46` |

## Fields driven through a form

Each value below is saved through the control and seen in the reopened form; `evidence.json` lists
every field and value with its case and the control's line.

| Form | Fields |
|---|---|
| Event (`EditElectionEventDataForm.tsx`) | `external_id` (OVCS binds it in the General section, editable while the event has none); `voting_channels` (one switch per channel, `:758-771`); `presentation.` `redirect_finish_url`, `kiosk_redirect_finish_url`, `css`, `voting_portal_countdown_policy` seconds, `elections_order`, `show_cast_vote_logs`, `skip_election_list`, `show_user_profile`, `logo_url`, `language_conf.language_detection_policy`, `voting_portal_datetime_format` (every value, `custom` with its pattern), `automatic_recount_policy` (radio), `materials.policy`, `contest_encryption_policy`, `decoded_ballot_inclusion_policy`, `ceremonies_policy`, `weighted_voting_policy`, `delegated_voting_policy`, `voting_portal_countdown_policy.policy`, `voter_signing_policy`, `voter_certificate_policy`, `enrollment`, `otp`; OVCS-only: `voter_accessibility_settings_policy`, `audio_instructions_policy`, `screen_capture_policy`, `file_integrity_policy`, `ballot_box_seal_policy`, `ballot_box_seal_record_policy` (offered with Seal at close), `batch_anonymity_policy`, `receipts.policy`, `receipts.checks_period_policy`, `receipts.checks_available_until` (the browser's zone is pinned, below); on both products: `custom_urls` `login`, `enrollment`, `saml` (saving also asks `set_custom_urls`, which writes Cloudflare page rules and DNS records, `packages/windmill/src/services/custom_url.rs:317-364`, `:549-609`; that effect is outside the stack and not asserted); OVCS-only again: `network_data_policy` (Privacy section; needs a pseudonymous event), `timezones.configured`, `timezones.primary`, `timezones.logs`, `lifecycle_policies.initialization_scope`, `lifecycle_policies.unsigned_scheduled_close` |
| Election (`Election/ElectionDataForm.tsx`) | `external_id`, `num_allowed_revotes`, `permission_label` (drawn for `permission-label-write`), `voting_channels`; `presentation.` `grace_period_secs`, `audit_button_cfg`, `cast_vote_confirm`, `contests_order`, `cast_vote_gold_level`, `start_screen_title_policy`, `initialization_report_policy`, `grace_period_policy`, `security_confirmation_policy`, `consolidated_report_policy`, `decline_to_vote_policy` and `blank_ballots_policy` (offered when the event encrypts contests together, `:587-593`), `voting_screen_back_policy`; `status.allow_tally`; OVCS-only `presentation.timezone` (one of the event's configured zones) |
| Contest (`Contest/EditContestDataForm.tsx`) | `external_id`, `min_votes`, `max_votes`, `winning_candidates_num`, `presentation.columns`, `presentation.max_selections_per_type`, `presentation.pagination_policy`, `counting_algorithm` (index values), `tally_configuration.tie_breaking_policy`, `is_acclaimed`; `presentation.` `under_vote_policy`, `candidates_order`, `invalid_vote_policy`, `blank_vote_policy`, `over_vote_policy`, `enable_checkable_lists`, `collapsible_lists`, `candidates_icon_checkbox_policy`, `allow_writeins`, `duplicated_rank_policy` and `preference_gaps_policy` (offered for instant runoff); OVCS-only `candidates_layout` |
| Candidate (`Candidate/CandidateDataForm.tsx`) | `type`, `external_id`; `presentation.` `subtype`, `is_category_list`, `is_disabled`, `is_explicit_invalid`, `is_explicit_blank`, `is_write_in`, `invalid_vote_position` |
| Area (`Area/FormContent.tsx`) | `name`, `description`, `annotations.weight` (drawn when the event weights votes by area), `parent_id` and `area_contest_ids` (reference autocompletes; the case adds a second area to its own fixture) |
| Tenant Look & Feel | `annotations.logo_url`, `annotations.css` (index scope `tenant.theme`), `settings.help_links` (shown as formatted JSON, compared as data) |
| Tenant Integrations | `settings.gapi_email`; release-10.1-only `settings.gapi_key` (`SettingsIntegrations.tsx:111-116` there) |
| Tenant Languages | `settings.language_conf` (French turned on, default language, detection policy); OVCS-only `settings.logs_timezone` |

Several settings of one form are changed in a single save where the values are independent
(`the administrator sets in the form    source=value ...`, which uses the control the source is bound
to), so every finite value is covered without an import per value.

## Not driven here

- `tenant.settings.gapi_key`: outside the OVCS index. OVCS stores the service account key through
  the `set_google_service_account_key` action, not in the tenant settings
  (`resources/Settings/SettingsIntegrations.tsx:37-40`, `:70-88`).
- No OVCS admin control: tenant `mail`, `sms`, `schedules`, `schedulesIds`, `i18n` (no Settings tab
  binds them); event `ballot_identity` (shown, immutable: `PrivacySettings.tsx:156-215` and the
  database trigger `check_ballot_privacy_identity`), `ballot_tracker_policy`,
  `electoral_log_signer_policy`, `publish_policy`, `keys_ceremony_policy`; `locked_down` is a read-only
  select (`EditElectionEventDataForm.tsx:2245-2259`); election `init_report`, `manual_start_voting_period`,
  `voting_period_end`, `tally`, `is_grace_priod`, `initialization_report_generated`; contest `is_active`,
  `voting_type`, `conditions` (create form or list filter only), `is_encrypted`, `base32_writeins`,
  `show_points`, `shuffle_categories`, `candidates_selection_policy`; candidate `is_public` (create form
  only: the routed edit view is `CandidateBaseTabs`, `App.tsx:208-212`).
- Values the form does not offer: `grace_period_policy` `grace-period-with-alert` (not in the admin's
  `EGracePeriodPolicy`, `packages/ui-core/src/types/ElectionPresentation.ts:113-116`).

## Artifacts

Three screenshots of a saved field after the form is opened again
(`admin-screenshots/event-logo-saved.png`, `tenant-logo-saved.png`, `candidate-type-saved.png`).
Each shows only the control the case changed, with its label. The app bar stays drawn at the top
while the page scrolls, so the control is scrolled with the mouse wheel until it is clear of the app
bar, and the capture is refused if it is not; the account menu is masked. A screenshot is refused on
any Keycloak page, with a password field on screen, or with authentication parameters in the
address. No credential, code, token or field value from the sign-in is logged.
