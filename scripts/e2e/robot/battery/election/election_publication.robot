# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Which election settings the ballot style builder carries into the
...              ballot style voters download, which values it refuses, and the two election
...              policies that change what a ballot may contain.
...
...              create_ballot_style contract: the election record of the battery fixture
...              is changed, sequent-core create_ballot_style builds the ballot style, and
...              the case reads the value back from it. It is not an observation of the
...              voting portal screens.
...              windmill's publication service is not run: it also adds the contests of
...              ancestor areas, refuses packed ballots over the size limit, checks the
...              slates of every published election and strips datafix annotations
...              (windmill services/ballot_styles/ballot_style.rs); election_stack.robot
...              covers publication on the stack.
Resource         election.resource
Test Tags        lane-core

*** Test Cases ***
The ballot style carries audit button shown
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    audit_button_cfg    show

The ballot style carries audit button hidden
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    audit_button_cfg    not-show

The ballot style carries audit button inside help
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    audit_button_cfg    show-in-help

An unknown audit button setting is refused by the ballot style builder
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    audit_button_cfg    sometimes    unknown variant `sometimes`

The ballot style carries asking for cast confirmation
    [Tags]    scope:election.presentation    field:cast_vote_confirm    value:true    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    cast_vote_confirm    true

The ballot style carries not asking for cast confirmation
    [Tags]    scope:election.presentation    field:cast_vote_confirm    value:false    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    cast_vote_confirm    false

A cast confirmation that is not true or false is refused by the ballot style builder
    [Tags]    scope:election.presentation    field:cast_vote_confirm    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    cast_vote_confirm    "yes"    expected a boolean

The ballot style carries gold level authentication for casting
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    cast_vote_gold_level    gold-level

The ballot style carries no gold level for casting
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    cast_vote_gold_level    no-gold-level

An unknown gold level policy is refused by the ballot style builder
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    cast_vote_gold_level    platinum    unknown variant `platinum`

The ballot style carries generating the consolidated report
    [Tags]    scope:election.presentation    field:consolidated_report_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    consolidated_report_policy    generate

The ballot style carries not generating the consolidated report
    [Tags]    scope:election.presentation    field:consolidated_report_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    consolidated_report_policy    do-not-generate

The ballot style carries alphabetical contest order
    [Tags]    scope:election.presentation    field:contests_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    contests_order    alphabetical

The ballot style carries custom contest order
    [Tags]    scope:election.presentation    field:contests_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    contests_order    custom

The ballot style carries random contest order
    [Tags]    scope:election.presentation    field:contests_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    contests_order    random

An unknown contest order is refused by the ballot style builder
    [Tags]    scope:election.presentation    field:contests_order    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    contests_order    by-size    unknown variant `by-size`

The ballot style carries election style sheet text
    [Tags]    scope:election.presentation    field:css    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    css    ".ballot { color: black; }"

The ballot style carries election voting period dates
    [Tags]    scope:election.presentation    field:dates    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    dates    {"start_date": "2026-11-02T08:00:00Z", "end_date": "2026-11-02T20:00:00Z"}

The ballot style carries election translations
    [Tags]    scope:election.presentation    field:i18n    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    i18n    {"en": {"name": "City council"}, "fr": {"name": "Conseil municipal"}}

The ballot style carries no grace period
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    grace_period_policy    no-grace-period

The ballot style carries a grace period without alert
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    grace_period_policy    grace-period-without-alert

An unknown grace period policy is refused by the ballot style builder
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    grace_period_policy    grace-period-with-alert    unknown variant `grace-period-with-alert`

The ballot style carries a grace period of zero seconds
    [Tags]    scope:election.presentation    field:grace_period_secs    value:0    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    grace_period_secs    0

The ballot style carries a grace period of fifteen minutes
    [Tags]    scope:election.presentation    field:grace_period_secs    value:900    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    grace_period_secs    900

A negative grace period is refused by the ballot style builder
    [Tags]    scope:election.presentation    field:grace_period_secs    value:negative    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    grace_period_secs    -1    invalid value: integer `-1`

The ballot style carries requiring the initialization report
    [Tags]    scope:election.presentation    field:initialization_report_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    initialization_report_policy    required

The ballot style carries not requiring the initialization report
    [Tags]    scope:election.presentation    field:initialization_report_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    initialization_report_policy    not-required

The ballot style carries no security confirmation
    [Tags]    scope:election.presentation    field:security_confirmation_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    security_confirmation_policy    none

The ballot style carries a mandatory security confirmation
    [Tags]    scope:election.presentation    field:security_confirmation_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    security_confirmation_policy    mandatory

The ballot style carries the election position among elections
    [Tags]    scope:election.presentation    field:sort_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    sort_order    3

The ballot style carries the election name as start screen title
    [Tags]    scope:election.presentation    field:start_screen_title_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    start_screen_title_policy    election

The ballot style carries the event name as start screen title
    [Tags]    scope:election.presentation    field:start_screen_title_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    start_screen_title_policy    election-event

The ballot style carries ending the voting period allowed
    [Tags]    scope:election.presentation    field:voting_period_end    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    voting_period_end    allowed

The ballot style carries ending the voting period disallowed
    [Tags]    scope:election.presentation    field:voting_period_end    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    voting_period_end    disallowed

The ballot style carries back from voting to the election list
    [Tags]    scope:election.presentation    field:voting_screen_back_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    voting_screen_back_policy    election-selection-screen

The ballot style carries back from voting to the start screen
    [Tags]    scope:election.presentation    field:voting_screen_back_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    voting_screen_back_policy    start-screen

The ballot style carries the election's time zone
    [Tags]    product:ovcs    scope:election.presentation    field:timezone    value:configured    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    timezone    Asia/Dubai

The ballot style gives an election without a time zone a null zone
    [Tags]    product:ovcs    scope:election.presentation    field:timezone    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.timezone is <absent>
    When the ballot style is built
    Then the ballot style election presentation setting timezone should be null

The ballot style carries a planned voting close with its zone
    [Tags]    product:ovcs    scope:election.presentation    field:planned_voting_close    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    planned_voting_close    {"scheduled_at": "2027-03-01T20:00:00Z", "timezone": "Asia/Dubai"}

The ballot style carries a planned voting close without a zone and writes no zone
    [Tags]    product:ovcs    scope:election.presentation.planned_voting_close    field:timezone    value:absent    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    planned_voting_close    {"scheduled_at": "2027-03-01T20:00:00Z"}

The ballot style writes no planned voting close for an election without one
    [Tags]    product:ovcs    scope:election.presentation    field:planned_voting_close    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.planned_voting_close is <absent>
    When the ballot style is built
    Then the ballot style election presentation setting planned_voting_close should be <absent>

A planned voting close without its date is refused by the ballot style builder
    [Tags]    product:ovcs    scope:election.presentation.planned_voting_close    field:scheduled_at    value:absent    layer:expected-refusal
    [Template]    The ballot style builder refuses the election presentation setting
    planned_voting_close    {"timezone": "Asia/Dubai"}    missing field `scheduled_at`

The ballot style gives an election without presentation the defaults
    [Tags]    scope:election    field:presentation    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation is <absent>
    When the ballot style is built
    Then the ballot style election presentation setting init_report should be allowed
    And the ballot style election presentation setting manual_start_voting_period should be allowed
    And the ballot style election presentation setting voting_period_end should be disallowed
    And the ballot style election presentation setting tally should be always-allow
    And the ballot style election presentation setting cast_vote_gold_level should be no-gold-level
    And the ballot style election presentation setting start_screen_title_policy should be election
    And the ballot style election presentation setting consolidated_report_policy should be do-not-generate

French as the election's default language gives the ballot style the French contest name
    [Tags]    scope:election.presentation    field:language_conf    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.i18n is {"en": {"name": "Council"}, "fr": {"name": "Conseil"}}
    And the election setting presentation.language_conf is {"default_language_code": "fr", "enabled_language_codes": ["en", "fr"]}
    When the ballot style is built
    Then the ballot style contest setting name should be Conseil
    And the ballot style election presentation setting language_conf.default_language_code should be fr

English as the election's default language gives the ballot style the English contest name
    [Tags]    scope:election.presentation    field:language_conf    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.i18n is {"en": {"name": "Council"}, "fr": {"name": "Conseil"}}
    And the election setting presentation.language_conf is {"default_language_code": "en", "enabled_language_codes": ["en", "fr"]}
    When the ballot style is built
    Then the ballot style contest setting name should be Council

Ballot encryption accepts a declined ballot when the election enables declining
    [Tags]    scope:election.presentation    field:decline_to_vote_policy    value:enabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.decline_to_vote_policy is enabled
    When the voter declines to vote
    Then the ballot style election presentation setting decline_to_vote_policy should be enabled
    And the ballot should be encrypted

Ballot encryption refuses a declined ballot when the election disables declining
    [Tags]    scope:election.presentation    field:decline_to_vote_policy    value:disabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.decline_to_vote_policy is disabled
    When the voter declines to vote
    Then encryption should be refused because Decline to vote is not enabled for this election

Ballot encryption accepts an entirely blank ballot when the election enables blank ballots
    [Tags]    scope:election.presentation    field:blank_ballots_policy    value:enabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.blank_ballots_policy is enabled
    When the voter casts an entirely blank ballot
    Then the ballot style election presentation setting blank_ballots_policy should be enabled
    And the ballot should be encrypted

Ballot encryption refuses an entirely blank ballot when the election disables blank ballots
    [Tags]    scope:election.presentation    field:blank_ballots_policy    value:disabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.blank_ballots_policy is disabled
    When the voter casts an entirely blank ballot
    Then encryption should be refused because Blank ballots is not enabled for this election

The ballot style carries the election description
    [Tags]    scope:election    field:description    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the election setting
    description    Elect two councillors    description    Elect two councillors

The ballot style carries unlimited revotes as zero
    [Tags]    scope:election    field:num_allowed_revotes    value:0    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the election setting
    num_allowed_revotes    0    num_allowed_revotes    0

The ballot style carries two allowed votes
    [Tags]    scope:election    field:num_allowed_revotes    value:2    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the election setting
    num_allowed_revotes    2    num_allowed_revotes    2

The ballot style carries a missing revote limit as missing
    [Tags]    scope:election    field:num_allowed_revotes    value:absent    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the election setting
    num_allowed_revotes    <absent>    num_allowed_revotes    null

The ballot style carries election annotations as text values
    [Tags]    scope:election    field:annotations    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the election setting
    annotations    {"ivr:i18n": "{\\"en\\":{}}"}    election_annotations    {"ivr:i18n": "{\\"en\\":{}}"}

The ballot style carries the IVR translation annotation of an election as text
    [Tags]    scope:election.annotations    field:ivr:i18n    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the election setting
    annotations    {"ivr:i18n": "{\\"fr\\":{\\"name\\":\\"Conseil\\"}}"}    election_annotations    {"ivr:i18n": "{\\"fr\\":{\\"name\\":\\"Conseil\\"}}"}

An election annotation that is not text is refused by the ballot style builder
    [Tags]    scope:election    field:annotations    layer:expected-refusal
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting annotations is {"ivr:i18n": {"en": {}}}
    When the ballot style is built
    Then building the ballot style should be refused because Error parsing election annotations

The ballot style carries the grace period flag true
    [Tags]    scope:election.presentation    field:is_grace_priod    value:true    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    is_grace_priod    true

The ballot style carries the grace period flag false
    [Tags]    scope:election.presentation    field:is_grace_priod    value:false    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    is_grace_priod    false

The ballot style carries allowing the initialization report
    [Tags]    scope:election.presentation    field:init_report    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    init_report    allowed

The ballot style carries disallowing the initialization report
    [Tags]    scope:election.presentation    field:init_report    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    init_report    disallowed

An initialization report flag inside the election presentation is dropped by the ballot style builder
    [Documentation]    The TypeScript ElectionPresentation declares initialization_report_generated,
    ...    but the Rust ElectionPresentation has no such field, so publication drops it.
    ...    The real flag is the election column of the same name, set by windmill.
    [Tags]    scope:election.presentation    field:initialization_report_generated    layer:import-persistence-publication-contract
    [Template]    The ballot style builder drops the election presentation setting
    initialization_report_generated    required

An initialization report flag not-required inside the election presentation is dropped by the ballot style builder
    [Tags]    scope:election.presentation    field:initialization_report_generated    layer:import-persistence-publication-contract
    [Template]    The ballot style builder drops the election presentation setting
    initialization_report_generated    not-required

The ballot style carries manual start always allowed
    [Tags]    scope:election.presentation    field:manual_start_voting_period    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    manual_start_voting_period    allowed

The ballot style carries manual start only after the initialization report
    [Tags]    scope:election.presentation    field:manual_start_voting_period    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    manual_start_voting_period    only-when-initialization-report-has-been-performed

The ballot style carries tally always allowed
    [Tags]    scope:election.presentation    field:tally    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    tally    always-allow

The ballot style carries tally allowed when the voting period ends
    [Tags]    scope:election.presentation    field:tally    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the election presentation setting unchanged
    tally    allow-when-voting-period-ends

*** Keywords ***
The event encrypts all contests of a ballot together
    the event setting presentation.contest_encryption_policy is multiple-contests

The ballot style keeps the election presentation setting unchanged
    [Arguments]    ${field}    ${value}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.${field} is ${value}
    When the ballot style is built
    Then the ballot style election presentation setting ${field} should be ${value}

The ballot style builder drops the election presentation setting
    [Arguments]    ${field}    ${value}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.${field} is ${value}
    When the ballot style is built
    Then the ballot style election presentation setting ${field} should be <absent>

The ballot style builder refuses the election presentation setting
    [Arguments]    ${field}    ${value}    ${reason}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.${field} is ${value}
    When the ballot style is built
    Then building the ballot style should be refused because ${reason}

The ballot style carries the election setting
    [Arguments]    ${path}    ${value}    ${published path}    ${expected}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting ${path} is ${value}
    When the ballot style is built
    Then the ballot style election setting ${published path} should be ${expected}
