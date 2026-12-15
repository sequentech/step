# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Election, contest, slate and area settings that the services
...              only carry: import stores them, windmill publishes them in the ballot style
...              voters download, and no service decides anything with them. Each case reads
...              one value back from the published ballot style of a named configuration in
...              stack-events.json, imported and published once per run. Values a service
...              does decide with (the multi-contest encoding derived from the over-vote
...              policy, the slate checks at import) are asserted as that decision.
...
...              These are publication contracts, not observations of the voting portal.
...              Settings only one product has (OVCS time zones and candidate layouts, release
...              10.1 slate alias, description and external id) are set by the `products` part
...              of their configuration in stack-events.json, and their cases carry the product tag.
Library          ../common/BatteryElection.py
Library          ElectionStack.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     20 minutes
Test Tags        lane-stack

*** Test Cases ***
The published ballot carries the gold level cast confirmation
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    value:gold-level    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.cast_vote_gold_level    "gold-level"

The published ballot carries the cast confirmation without gold level
    [Tags]    scope:election.presentation    field:cast_vote_gold_level    value:no-gold-level    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.cast_vote_gold_level    "no-gold-level"

The published ballot asks for a consolidated report
    [Tags]    scope:election.presentation    field:consolidated_report_policy    value:generate    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.consolidated_report_policy    "generate"

The published ballot asks for no consolidated report
    [Tags]    scope:election.presentation    field:consolidated_report_policy    value:do-not-generate    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.consolidated_report_policy    "do-not-generate"

The published ballot carries the election start and end dates
    [Tags]    scope:election.presentation    field:dates    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.dates    {"start_date": "2026-03-01T08:00:00.000Z", "end_date": "2026-03-01T20:00:00.000Z"}

The published ballot carries the contest's external identifier
    [Tags]    scope:contest    field:external_id    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    contests.0.external_id    "north-seat-2026"

The published ballot carries the contest encryption flag true
    [Tags]    scope:contest    field:is_encrypted    value:true    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    contests.0.is_encrypted    true

The published ballot carries the contest encryption flag false
    [Tags]    scope:contest    field:is_encrypted    value:false    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    contests.0.is_encrypted    false

The published ballot lets voters select lists only
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    value:allow-selecting-lists    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    contests.0.presentation.enable_checkable_lists    "allow-selecting-lists"

The published ballot turns checkable lists off
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    value:disabled    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    contests.0.presentation.enable_checkable_lists    "disabled"

The published ballot carries the contest show points flag true
    [Tags]    scope:contest.presentation    field:show_points    value:true    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation carries
    published-north    show_points    true

The published ballot carries the contest show points flag false
    [Tags]    scope:contest.presentation    field:show_points    value:false    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation carries
    published-south    show_points    false

The published ballot carries the candidate type heading name
    [Tags]    scope:contest.presentation.types_presentation    field:name    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation carries
    published-north    types_presentation.councillor.name    "Councillors"

The published ballot carries no candidate type heading name for a contest that sets none
    [Tags]    scope:contest.presentation.types_presentation    field:name    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation has no candidate type headings
    published-south

The published ballot carries the candidate subtype heading name
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation    field:name    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation carries
    published-north    types_presentation.councillor.subtypes_presentation.ward.name    "Ward seats"

The published ballot carries no candidate subtype heading name for a type that sets none
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation    field:name    layer:import-persistence-publication-contract
    Given the configured election event published-north is imported and published
    Then the stored contest has no "presentation.types_presentation.mayor.subtypes_presentation" setting
    And the published ballot style setting "contests.0.presentation.types_presentation.mayor.subtypes_presentation" should be null
    And the published ballot style setting "contests.0.presentation.types_presentation.mayor.name" should be "Mayor"

The published ballot carries the expanded multi-contest encoding derived from over-vote policy allowed
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:allowed    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the contest setting "presentation.over_vote_policy" is "allowed"
    And the administrator imports the election event
    And the trustees complete the automatic key ceremony
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.presentation.over_vote_policy" should be "allowed"
    And the published ballot style setting "multi_contest_encoding_mode" should be "expanded-capacity"

The published ballot carries the expanded multi-contest encoding derived from over-vote policy allowed-with-msg
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:allowed-with-msg    layer:service-behaviour
    [Template]    Publication derives the multi-contest encoding from the over-vote policy
    published-north    "allowed-with-msg"    "expanded-capacity"

The published ballot carries the expanded multi-contest encoding derived from over-vote policy allowed-with-msg-and-alert
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:allowed-with-msg-and-alert    layer:service-behaviour
    [Template]    Publication derives the multi-contest encoding from the over-vote policy
    published-south    "allowed-with-msg-and-alert"    "expanded-capacity"

The published ballot carries the legacy multi-contest encoding derived from over-vote policy not-allowed-with-msg-and-alert
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:not-allowed-with-msg-and-alert    layer:service-behaviour
    [Template]    Publication derives the multi-contest encoding from the over-vote policy
    published-east    "not-allowed-with-msg-and-alert"    "legacy"

The published ballot carries the legacy multi-contest encoding derived from over-vote policy not-allowed-with-msg-and-disable
    [Tags]    scope:contest.presentation    field:over_vote_policy    value:not-allowed-with-msg-and-disable    layer:service-behaviour
    [Template]    Publication derives the multi-contest encoding from the over-vote policy
    published-west    "not-allowed-with-msg-and-disable"    "legacy"

The published ballot carries the paper grid candidate layout
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    value:paper-grid    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation carries
    published-north    candidates_layout    "paper-grid"

The published ballot carries the list candidate layout
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    value:list    layer:import-persistence-publication-contract
    [Template]    The stored and published contest presentation carries
    published-south    candidates_layout    "list"

The published ballot carries the election's time zone
    [Tags]    product:ovcs    scope:election.presentation    field:timezone    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.timezone    "Asia/Dubai"

The published ballot carries a planned voting close with its zone
    [Tags]    product:ovcs    scope:election.presentation    field:planned_voting_close    field:scheduled_at    field:timezone    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.planned_voting_close    {"scheduled_at": "2027-03-01T20:00:00Z", "timezone": "Asia/Dubai"}

The published ballot carries a planned voting close without a zone
    [Tags]    product:ovcs    scope:election.presentation.planned_voting_close    field:timezone    value:absent    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.planned_voting_close    {"scheduled_at": "2027-03-01T20:00:00Z"}

The published ballot carries the area's aggregate results tally operation
    [Tags]    scope:area.annotations    field:tally_operation    value:aggregate-results    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-east    area_annotations.tally_operation    "aggregate-results"

The published slates ask phone candidate lists to start collapsed
    [Tags]    scope:election.annotations.sequent.slates    field:mobile_candidate_lists    value:collapsed    layer:import-persistence-publication-contract
    Given the configured election event published-north is imported and published
    Then the published slate configuration should have mobile_candidate_lists "collapsed"
    And the published slate configuration should have version 1

The published slates ask phone candidate lists to start expanded
    [Tags]    scope:election.annotations.sequent.slates    field:mobile_candidate_lists    value:expanded    layer:import-persistence-publication-contract
    Given the configured election event published-south is imported and published
    Then the published slate configuration should have mobile_candidate_lists "expanded"

The published slate carries its id and names
    [Tags]    scope:slate    field:id    field:name    layer:import-persistence-publication-contract
    Given the configured election event published-north is imported and published
    Then the published slate blue should have name {"en": "Blue team", "fr": "Équipe bleue"}

The published slate carries its id, names, alias, description and external identifier
    [Tags]    product:release-10.1    scope:slate    field:id    field:name    field:alias    field:description    field:external_id    layer:import-persistence-publication-contract
    Given the configured election event published-north is imported and published
    Then the published slate blue should have name {"en": "Blue team", "fr": "Équipe bleue"}
    And the published slate blue should have alias "Blue"
    And the published slate blue should have description "Two councillors for the north"
    And the published slate blue should have external_id "blue-2026"

The published slate carries the exact members its configuration lists, in order
    [Tags]    scope:slate    field:members    layer:import-persistence-publication-contract
    Given the configured election event published-west is imported and published
    Then the published slate blue should list exactly Carol and Alice in the contest
    And the published slate green should list exactly Bob in the contest

Import refuses a slate configuration of version 2
    [Tags]    scope:election.annotations.sequent.slates    field:version    layer:expected-refusal
    [Template]    Import refuses the slate configuration
    {"version": 2, "slates": [{"id": "blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}"]}}]}
    ...    the slate configuration version must be 1, found 2

Import refuses a slate id that starts with a hyphen
    [Tags]    scope:slate    field:id    layer:expected-refusal
    [Template]    Import refuses the slate configuration
    {"version": 1, "slates": [{"id": "-blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}"]}}]}
    ...    a slate id starts with a letter or digit and has up to 64 letters, digits, hyphens or underscores; found '-blue'

Import refuses a slate with an empty English name
    [Tags]    scope:slate    field:name    layer:expected-refusal
    [Template]    Import refuses the slate configuration
    {"version": 1, "slates": [{"id": "blue", "name": {"en": ""}, "members": {"{contest}": ["{Alice}"]}}]}
    ...    slate 'blue' has an empty name in 'en'

Import refuses a slate alias of 121 characters
    [Tags]    product:release-10.1    scope:slate    field:alias    layer:expected-refusal
    [Template]    Import refuses the slate configuration
    {"version": 1, "slates": [{"id": "blue", "name": {"en": "Blue team"}, "alias": "${{'a' * 121}}", "members": {"{contest}": ["{Alice}"]}}]}
    ...    the alias of slate 'blue' is longer than 120 characters

Import refuses a slate description of 1001 characters
    [Tags]    product:release-10.1    scope:slate    field:description    layer:expected-refusal
    [Template]    Import refuses the slate configuration
    {"version": 1, "slates": [{"id": "blue", "name": {"en": "Blue team"}, "description": "${{'d' * 1001}}", "members": {"{contest}": ["{Alice}"]}}]}
    ...    the description of slate 'blue' is longer than 1000 characters

Import refuses a slate external identifier of 256 characters
    [Tags]    product:release-10.1    scope:slate    field:external_id    layer:expected-refusal
    [Template]    Import refuses the slate configuration
    {"version": 1, "slates": [{"id": "blue", "name": {"en": "Blue team"}, "external_id": "${{'x' * 256}}", "members": {"{contest}": ["{Alice}"]}}]}
    ...    the external_id of slate 'blue' is longer than 255 characters

The published ballot carries the init report setting allowed
    [Tags]    scope:election.presentation    field:init_report    value:allowed    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.init_report    "allowed"

The published ballot carries the init report setting disallowed
    [Tags]    scope:election.presentation    field:init_report    value:disallowed    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.init_report    "disallowed"

The published ballot carries the grace period flag true
    [Tags]    scope:election.presentation    field:is_grace_priod    value:true    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.is_grace_priod    true

The published ballot carries the grace period flag false
    [Tags]    scope:election.presentation    field:is_grace_priod    value:false    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.is_grace_priod    false

The published ballot carries the manual start setting allowed
    [Tags]    scope:election.presentation    field:manual_start_voting_period    value:allowed    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.manual_start_voting_period    "allowed"

The published ballot carries the manual start setting only after the initialization report
    [Tags]    scope:election.presentation    field:manual_start_voting_period    value:only-when-initialization-report-has-been-performed    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.manual_start_voting_period    "only-when-initialization-report-has-been-performed"

The published ballot carries the tally setting always allowed
    [Tags]    scope:election.presentation    field:tally    value:always-allow    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-north    election_presentation.tally    "always-allow"

The published ballot carries the tally setting allowed when the voting period ends
    [Tags]    scope:election.presentation    field:tally    value:allow-when-voting-period-ends    layer:import-persistence-publication-contract
    [Template]    The published ballot style of the configured event carries
    published-south    election_presentation.tally    "allow-when-voting-period-ends"

The stored election keeps an initialization report flag required that the published ballot drops
    [Tags]    scope:election.presentation    field:initialization_report_generated    value:required    layer:import-persistence-publication-contract
    [Template]    The stored election keeps a presentation flag the published ballot drops
    published-north    initialization_report_generated    "required"

The stored election keeps an initialization report flag not-required that the published ballot drops
    [Tags]    scope:election.presentation    field:initialization_report_generated    value:not-required    layer:import-persistence-publication-contract
    [Template]    The stored election keeps a presentation flag the published ballot drops
    published-south    initialization_report_generated    "not-required"

*** Keywords ***
The published ballot style of the configured event carries
    [Arguments]    ${configuration}    ${path}    ${expected}
    Given the configured election event ${configuration} is imported and published
    Then the published ballot style setting "${path}" should be ${expected}

The stored election keeps a presentation flag the published ballot drops
    [Arguments]    ${configuration}    ${flag}    ${expected}
    Given the configured election event ${configuration} is imported and published
    Then the stored election setting "presentation.${flag}" should be ${expected}
    And the published ballot style should have no "election_presentation.${flag}" setting

The stored and published contest presentation carries
    [Arguments]    ${configuration}    ${path}    ${expected}
    Given the configured election event ${configuration} is imported and published
    Then the stored contest setting "presentation.${path}" should be ${expected}
    And the published ballot style setting "contests.0.presentation.${path}" should be ${expected}

The stored and published contest presentation has no candidate type headings
    [Arguments]    ${configuration}
    Given the configured election event ${configuration} is imported and published
    Then the stored contest has no "presentation.types_presentation" setting
    And the published ballot style setting "contests.0.presentation.types_presentation" should be null

Publication derives the multi-contest encoding from the over-vote policy
    [Arguments]    ${configuration}    ${policy}    ${encoding}
    Given the configured election event ${configuration} is imported and published
    Then the published ballot style setting "contests.0.presentation.over_vote_policy" should be ${policy}
    And the published ballot style setting "multi_contest_encoding_mode" should be ${encoding}

Import refuses the slate configuration
    [Arguments]    ${configuration}    ${reason}
    Given a synthetic election event with 1 eligible voters
    And the election slate configuration is    ${configuration}
    Then importing the election event should be refused
    And the import refusal should report "${reason}"
    And no election from this case's import file should be stored
