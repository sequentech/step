# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Which election settings reach the ballot voters download, which values
...              publication refuses, and the two election policies that change what a
...              ballot may contain.
...
...              Publication contract: the election record of the release fixture is
...              changed, the release publication code (sequent-core create_ballot_style)
...              builds the ballot style, and the case reads the value back from it. This is
...              not an observation of the voting portal screens.
Resource         election.resource
Test Tags        lane-core

*** Test Cases ***
The published ballot carries: audit button shown
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    audit_button_cfg    show

The published ballot carries: audit button hidden
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    audit_button_cfg    not-show

The published ballot carries: audit button inside help
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    audit_button_cfg    show-in-help

An unknown audit button setting is refused at publication
    [Tags]    scope:election.presentation    field:audit_button_cfg    layer:expected-refusal
    [Template]    The election presentation setting is refused at publication
    audit_button_cfg    sometimes    unknown variant `sometimes`

The published ballot carries: asking for cast confirmation
    [Tags]    scope:election.presentation    field:cast_vote_confirm    value:true    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    cast_vote_confirm    true

The published ballot carries: not asking for cast confirmation
    [Tags]    scope:election.presentation    field:cast_vote_confirm    value:false    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    cast_vote_confirm    false

A cast confirmation that is not true or false is refused at publication
    [Tags]    scope:election.presentation    field:cast_vote_confirm    layer:expected-refusal
    [Template]    The election presentation setting is refused at publication
    cast_vote_confirm    "yes"    expected a boolean

The published ballot carries: gold level authentication for casting
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    cast_vote_gold_level    gold-level

The published ballot carries: no gold level for casting
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    cast_vote_gold_level    no-gold-level

An unknown gold level policy is refused at publication
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    layer:expected-refusal
    [Template]    The election presentation setting is refused at publication
    cast_vote_gold_level    platinum    unknown variant `platinum`

The published ballot carries: generating the consolidated report
    [Tags]    scope:election.presentation    field:consolidated_report_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    consolidated_report_policy    generate

The published ballot carries: not generating the consolidated report
    [Tags]    scope:election.presentation    field:consolidated_report_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    consolidated_report_policy    do-not-generate

The published ballot carries: alphabetical contest order
    [Tags]    scope:election.presentation    field:contests_order    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    contests_order    alphabetical

The published ballot carries: custom contest order
    [Tags]    scope:election.presentation    field:contests_order    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    contests_order    custom

The published ballot carries: random contest order
    [Tags]    scope:election.presentation    field:contests_order    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    contests_order    random

An unknown contest order is refused at publication
    [Tags]    scope:election.presentation    field:contests_order    layer:expected-refusal
    [Template]    The election presentation setting is refused at publication
    contests_order    by-size    unknown variant `by-size`

The published ballot carries: election style sheet text
    [Tags]    scope:election.presentation    field:css    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    css    ".ballot { color: black; }"

The published ballot carries: election voting period dates
    [Tags]    scope:election.presentation    field:dates    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    dates    {"start_date": "2026-11-02T08:00:00Z", "end_date": "2026-11-02T20:00:00Z"}

The published ballot carries: election translations
    [Tags]    scope:election.presentation    field:i18n    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    i18n    {"en": {"name": "City council"}, "fr": {"name": "Conseil municipal"}}

The published ballot carries: no grace period
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    grace_period_policy    no-grace-period

The published ballot carries: a grace period without alert
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    grace_period_policy    grace-period-without-alert

An unknown grace period policy is refused at publication
    [Tags]    scope:election.presentation    field:grace_period_policy    layer:expected-refusal
    [Template]    The election presentation setting is refused at publication
    grace_period_policy    grace-period-with-alert    unknown variant `grace-period-with-alert`

The published ballot carries: a grace period of zero seconds
    [Tags]    scope:election.presentation    field:grace_period_secs    value:0    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    grace_period_secs    0

The published ballot carries: a grace period of fifteen minutes
    [Tags]    scope:election.presentation    field:grace_period_secs    value:900    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    grace_period_secs    900

A negative grace period is refused at publication
    [Tags]    scope:election.presentation    field:grace_period_secs    value:negative    layer:expected-refusal
    [Template]    The election presentation setting is refused at publication
    grace_period_secs    -1    invalid value: integer `-1`

The published ballot carries: the grace period flag true
    [Tags]    scope:election.presentation    field:is_grace_priod    value:true    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    is_grace_priod    true

The published ballot carries: the grace period flag false
    [Tags]    scope:election.presentation    field:is_grace_priod    value:false    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    is_grace_priod    false

The published ballot carries: allowing the initialization report
    [Tags]    scope:election.presentation    field:init_report    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    init_report    allowed

The published ballot carries: disallowing the initialization report
    [Tags]    scope:election.presentation    field:init_report    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    init_report    disallowed

The published ballot carries: requiring the initialization report
    [Tags]    scope:election.presentation    field:initialization_report_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    initialization_report_policy    required

The published ballot carries: not requiring the initialization report
    [Tags]    scope:election.presentation    field:initialization_report_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    initialization_report_policy    not-required

An initialization report flag inside the election presentation is dropped at publication
    [Documentation]    The TypeScript ElectionPresentation declares initialization_report_generated,
    ...    but the release Rust ElectionPresentation has no such field, so publication drops it.
    ...    The real flag is the election column of the same name, set by windmill.
    [Tags]    scope:election.presentation    field:initialization_report_generated    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is dropped at publication
    initialization_report_generated    required

An initialization report flag not-required inside the election presentation is dropped at publication
    [Tags]    scope:election.presentation    field:initialization_report_generated    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is dropped at publication
    initialization_report_generated    not-required

The published ballot carries: manual start always allowed
    [Tags]    scope:election.presentation    field:manual_start_voting_period    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    manual_start_voting_period    allowed

The published ballot carries: manual start only after the initialization report
    [Tags]    scope:election.presentation    field:manual_start_voting_period    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    manual_start_voting_period    only-when-initialization-report-has-been-performed

The published ballot carries: no security confirmation
    [Tags]    scope:election.presentation    field:security_confirmation_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    security_confirmation_policy    none

The published ballot carries: a mandatory security confirmation
    [Tags]    scope:election.presentation    field:security_confirmation_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    security_confirmation_policy    mandatory

The published ballot carries: the election position among elections
    [Tags]    scope:election.presentation    field:sort_order    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    sort_order    3

The published ballot carries: the election name as start screen title
    [Tags]    scope:election.presentation    field:start_screen_title_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    start_screen_title_policy    election

The published ballot carries: the event name as start screen title
    [Tags]    scope:election.presentation    field:start_screen_title_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    start_screen_title_policy    election-event

The published ballot carries: tally always allowed
    [Tags]    scope:election.presentation    field:tally    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    tally    always-allow

The published ballot carries: tally allowed when the voting period ends
    [Tags]    scope:election.presentation    field:tally    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    tally    allow-when-voting-period-ends

The published ballot carries: ending the voting period allowed
    [Tags]    scope:election.presentation    field:voting_period_end    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    voting_period_end    allowed

The published ballot carries: ending the voting period disallowed
    [Tags]    scope:election.presentation    field:voting_period_end    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    voting_period_end    disallowed

The published ballot carries: back from voting to the election list
    [Tags]    scope:election.presentation    field:voting_screen_back_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    voting_screen_back_policy    election-selection-screen

The published ballot carries: back from voting to the start screen
    [Tags]    scope:election.presentation    field:voting_screen_back_policy    layer:import-persistence-publication-contract
    [Template]    The election presentation setting is published unchanged
    voting_screen_back_policy    start-screen

An election without presentation is published with the release defaults
    [Tags]    scope:election    field:presentation    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation is <absent>
    When the administrator publishes the ballot
    Then the published election presentation setting init_report should be allowed
    And the published election presentation setting manual_start_voting_period should be allowed
    And the published election presentation setting voting_period_end should be disallowed
    And the published election presentation setting tally should be always-allow
    And the published election presentation setting cast_vote_gold_level should be no-gold-level
    And the published election presentation setting start_screen_title_policy should be election
    And the published election presentation setting consolidated_report_policy should be do-not-generate

French as the election's default language publishes the French contest name
    [Tags]    scope:election.presentation    field:language_conf    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.i18n is {"en": {"name": "Council"}, "fr": {"name": "Conseil"}}
    And the election setting presentation.language_conf is {"default_language_code": "fr", "enabled_language_codes": ["en", "fr"]}
    When the administrator publishes the ballot
    Then the published contest setting name should be Conseil
    And the published election presentation setting language_conf.default_language_code should be fr

English as the election's default language publishes the English contest name
    [Tags]    scope:election.presentation    field:language_conf    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.i18n is {"en": {"name": "Council"}, "fr": {"name": "Conseil"}}
    And the election setting presentation.language_conf is {"default_language_code": "en", "enabled_language_codes": ["en", "fr"]}
    When the administrator publishes the ballot
    Then the published contest setting name should be Council

Release ballot encryption accepts a declined ballot when the election enables declining
    [Tags]    scope:election.presentation    field:decline_to_vote_policy    value:enabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.decline_to_vote_policy is enabled
    When the voter declines to vote
    Then the published election presentation setting decline_to_vote_policy should be enabled
    And the ballot should be encrypted

Release ballot encryption refuses a declined ballot when the election disables declining
    [Tags]    scope:election.presentation    field:decline_to_vote_policy    value:disabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.decline_to_vote_policy is disabled
    When the voter declines to vote
    Then encryption should be refused because Decline to vote is not enabled for this election

Release ballot encryption accepts an entirely blank ballot when the election enables blank ballots
    [Tags]    scope:election.presentation    field:blank_ballots_policy    value:enabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.blank_ballots_policy is enabled
    When the voter casts an entirely blank ballot
    Then the published election presentation setting blank_ballots_policy should be enabled
    And the ballot should be encrypted

Release ballot encryption refuses an entirely blank ballot when the election disables blank ballots
    [Tags]    scope:election.presentation    field:blank_ballots_policy    value:disabled    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the event encrypts all contests of a ballot together
    And the election setting presentation.blank_ballots_policy is disabled
    When the voter casts an entirely blank ballot
    Then encryption should be refused because Blank ballots is not enabled for this election

The published ballot carries: the election description
    [Tags]    scope:election    field:description    layer:import-persistence-publication-contract
    [Template]    The election setting is published
    description    Elect two councillors    description    Elect two councillors

Unlimited revotes are published as zero
    [Tags]    scope:election    field:num_allowed_revotes    value:0    layer:import-persistence-publication-contract
    [Template]    The election setting is published
    num_allowed_revotes    0    num_allowed_revotes    0

The published ballot carries: two allowed votes
    [Tags]    scope:election    field:num_allowed_revotes    value:2    layer:import-persistence-publication-contract
    [Template]    The election setting is published
    num_allowed_revotes    2    num_allowed_revotes    2

A missing revote limit is published as missing
    [Tags]    scope:election    field:num_allowed_revotes    value:absent    layer:import-persistence-publication-contract
    [Template]    The election setting is published
    num_allowed_revotes    <absent>    num_allowed_revotes    null

Election annotations are published as text values
    [Tags]    scope:election    field:annotations    layer:import-persistence-publication-contract
    [Template]    The election setting is published
    annotations    {"ivr:i18n": "{\\"en\\":{}}"}    election_annotations    {"ivr:i18n": "{\\"en\\":{}}"}

The IVR translation annotation of an election is published as text
    [Tags]    scope:election.annotations    field:ivr:i18n    layer:import-persistence-publication-contract
    [Template]    The election setting is published
    annotations    {"ivr:i18n": "{\\"fr\\":{\\"name\\":\\"Conseil\\"}}"}    election_annotations    {"ivr:i18n": "{\\"fr\\":{\\"name\\":\\"Conseil\\"}}"}

An election annotation that is not text is refused at publication
    [Tags]    scope:election    field:annotations    layer:expected-refusal
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting annotations is {"ivr:i18n": {"en": {}}}
    When the administrator publishes the ballot
    Then publication should be refused because Error parsing election annotations

*** Keywords ***
The event encrypts all contests of a ballot together
    the event setting presentation.contest_encryption_policy is multiple-contests

The election presentation setting is published unchanged
    [Arguments]    ${field}    ${value}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.${field} is ${value}
    When the administrator publishes the ballot
    Then the published election presentation setting ${field} should be ${value}

The election presentation setting is dropped at publication
    [Arguments]    ${field}    ${value}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.${field} is ${value}
    When the administrator publishes the ballot
    Then the published election presentation setting ${field} should be <absent>

The election presentation setting is refused at publication
    [Arguments]    ${field}    ${value}    ${reason}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting presentation.${field} is ${value}
    When the administrator publishes the ballot
    Then publication should be refused because ${reason}

The election setting is published
    [Arguments]    ${path}    ${value}    ${published path}    ${expected}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the election setting ${path} is ${value}
    When the administrator publishes the ballot
    Then the published election setting ${published path} should be ${expected}
