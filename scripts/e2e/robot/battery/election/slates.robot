# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Slates: named groups of candidates a voter can choose in one step.
...
...              The slate configuration is the election annotation `sequent.slates`. The
...              ballot style builder checks it (create_ballot_style calls
...              election_config::slates::check_ballot_style, sequent-core ballot_style.rs:194-204)
...              and the slate code applies a chosen slate to the voter's marks, as the voting
...              portal does through sequent-core. A slate has only id, name and members on OVCS
...              (election_config/slates/mod.rs:72-80, deny_unknown_fields), so any other slate
...              field is refused as unknown. `{Alice}` in a configuration stands for Alice's candidate id
...              and `{contest}` for the council contest id.
Resource         election.resource
Test Tags        lane-core

*** Variables ***
${BLUE}          {"id": "blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}", "{Bob}"]}}
${GREEN}         {"id": "green", "name": {"en": "Green team"}, "members": {"{contest}": ["{Carol}"]}}

*** Test Cases ***
The slate rules replace the voter's marks with the slate's candidates
    [Tags]    scope:election.annotations.sequent.slates    field:slates    layer:core-library
    Given a two-seat contest with the slates    ${BLUE}, ${GREEN}
    When the voter chooses slate blue after marking Carol
    Then the selection should become Alice and Bob
    And choosing the slate should remove a mark the voter made

The slate rules remove nothing when the voter's marks already match the slate
    [Tags]    scope:slate    field:members    layer:core-library
    Given a two-seat contest with the slates    ${BLUE}, ${GREEN}
    When the voter chooses slate green after marking Carol
    Then the selection should become Carol
    And choosing the slate should keep a mark the voter made

The ballot style carries slates in the order they are configured
    [Tags]    scope:slate    field:id    layer:core-library
    Given a two-seat contest with the slates    ${GREEN}, ${BLUE}
    When the voter chooses slate blue after marking nothing
    Then the ballot style slates should be green and blue

Version 1 of the slate configuration is accepted
    [Tags]    scope:election.annotations.sequent.slates    field:version    value:1    layer:core-library
    Given a two-seat contest with the slate configuration    {"version": 1, "slates": [${BLUE}]}
    When the ballot style is built
    Then building the ballot style should succeed

Version 2 of the slate configuration is refused by the ballot style builder
    [Tags]    scope:election.annotations.sequent.slates    field:version    value:2    layer:expected-refusal
    Given a two-seat contest with the slate configuration    {"version": 2, "slates": [${BLUE}]}
    When the ballot style is built
    Then building the ballot style should be refused because the slate configuration version must be 1, found 2

A slate configuration without a version is refused by the ballot style builder
    [Tags]    scope:election.annotations.sequent.slates    field:version    value:absent    layer:expected-refusal
    Given a two-seat contest with the slate configuration    {"slates": [${BLUE}]}
    When the ballot style is built
    Then building the ballot style should be refused because the slate configuration version must be 1, found none

The ballot style asks phone candidate lists to start collapsed when configured collapsed
    [Tags]    scope:election.annotations.sequent.slates    field:mobile_candidate_lists    value:collapsed    layer:core-library
    Given a two-seat contest with the slate configuration    {"version": 1, "mobile_candidate_lists": "collapsed", "slates": [${BLUE}]}
    When the voter chooses slate blue after marking nothing
    Then the phone candidate lists should start collapsed

The ballot style asks phone candidate lists to start expanded when configured expanded
    [Tags]    scope:election.annotations.sequent.slates    field:mobile_candidate_lists    value:expanded    layer:core-library
    Given a two-seat contest with the slate configuration    {"version": 1, "mobile_candidate_lists": "expanded", "slates": [${BLUE}]}
    When the voter chooses slate blue after marking nothing
    Then the phone candidate lists should start expanded

The ballot style asks phone candidate lists to start collapsed when not configured
    [Tags]    scope:election.annotations.sequent.slates    field:mobile_candidate_lists    value:absent    layer:core-library
    Given a two-seat contest with the slate configuration    {"version": 1, "slates": [${BLUE}]}
    When the voter chooses slate blue after marking nothing
    Then the phone candidate lists should start collapsed

An unknown phone list setting is refused by the ballot style builder
    [Tags]    scope:election.annotations.sequent.slates    field:mobile_candidate_lists    layer:expected-refusal
    Given a two-seat contest with the slate configuration    {"version": 1, "mobile_candidate_lists": "folded", "slates": [${BLUE}]}
    When the ballot style is built
    Then building the ballot style should be refused because the slate configuration is not valid

A slate id that starts with a hyphen is refused by the ballot style builder
    [Tags]    scope:slate    field:id    layer:expected-refusal
    Given a two-seat contest with the slates    {"id": "-blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}"]}}
    When the ballot style is built
    Then building the ballot style should be refused because a slate id starts with a letter or digit

Two slates with the same id are refused by the ballot style builder
    [Tags]    scope:slate    field:id    layer:expected-refusal
    Given a two-seat contest with the slates    ${BLUE}, {"id": "blue", "name": {"en": "Other"}, "members": {"{contest}": ["{Carol}"]}}
    When the ballot style is built
    Then building the ballot style should be refused because two slates have the id 'blue'

A slate without a name is refused by the ballot style builder
    [Tags]    scope:slate    field:name    layer:expected-refusal
    Given a two-seat contest with the slates    {"id": "blue", "name": {}, "members": {"{contest}": ["{Alice}"]}}
    When the ballot style is built
    Then building the ballot style should be refused because slate 'blue' needs a name

Two slates with the same English name are refused by the ballot style builder
    [Tags]    scope:slate    field:name    layer:expected-refusal
    Given a two-seat contest with the slates    ${BLUE}, {"id": "navy", "name": {"en": "blue team"}, "members": {"{contest}": ["{Carol}"]}}
    When the ballot style is built
    Then building the ballot style should be refused because two slates are named 'blue team' in 'en'

A slate without candidates is refused by the ballot style builder
    [Tags]    scope:slate    field:members    layer:expected-refusal
    Given a two-seat contest with the slates    {"id": "blue", "name": {"en": "Blue team"}, "members": {}}
    When the ballot style is built
    Then building the ballot style should be refused because slate 'blue' has no candidates

A candidate in two slates is refused by the ballot style builder
    [Tags]    scope:slate    field:members    layer:expected-refusal
    Given a two-seat contest with the slates    ${BLUE}, {"id": "green", "name": {"en": "Green team"}, "members": {"{contest}": ["{Bob}"]}}
    When the ballot style is built
    Then building the ballot style should be refused because a candidate belongs to one slate at most

The ballot style carries a slate name per language
    [Tags]    scope:slate    field:name    layer:core-library
    Given a two-seat contest with the slates    {"id": "blue", "name": {"en": "Blue team", "fr": "Équipe bleue"}, "members": {"{contest}": ["{Alice}"]}}
    When the voter chooses slate blue after marking nothing
    Then the ballot style slate blue should have name {"en": "Blue team", "fr": "Équipe bleue"}

An unknown slate field is refused by the ballot style builder
    [Tags]    scope:slate    field:members    layer:expected-refusal
    Given a two-seat contest with the slates    {"id": "blue", "name": {"en": "Blue team"}, "colour": "blue", "members": {"{contest}": ["{Alice}"]}}
    When the ballot style is built
    Then building the ballot style should be refused because unknown field `colour`

*** Keywords ***
A two-seat contest with the slates
    [Arguments]    ${slates}
    A two-seat contest with the slate configuration    {"version": 1, "slates": [${slates}]}

A two-seat contest with the slate configuration
    [Arguments]    ${configuration}
    A council contest with permissive policies where voters choose between 0 and 2 candidates
    the slate configuration is    ${configuration}
