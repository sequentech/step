# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Which contest settings reach the ballot that voters download, and which
...              values publication refuses.
...
...              Publication contract: the contest record of the release fixture is changed,
...              then the release publication code (sequent-core create_ballot_style, as
...              windmill calls it) builds the ballot style, and the case reads the value
...              back from that ballot style. This shows the setting is carried to the
...              voting portal; it is not an observation of what the portal shows.
Resource         election.resource
Test Tags        lane-core

*** Test Cases ***
Plurality-at-large is published as the contest's counting method
    [Tags]    scope:contest    field:counting_algorithm    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    counting_algorithm    plurality-at-large    contest    counting_algorithm    plurality-at-large

Instant-runoff is published as the contest's counting method
    [Tags]    scope:contest    field:counting_algorithm    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    counting_algorithm    instant-runoff    contest    counting_algorithm    instant-runoff

An unknown counting method is refused at publication
    [Tags]    scope:contest    field:counting_algorithm    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    counting_algorithm    bogus    Error parsing CountingAlgorithm

A contest without a counting method is refused at publication
    [Tags]    scope:contest    field:counting_algorithm    value:absent    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    counting_algorithm    <absent>    Error parsing CountingAlgorithm

The published ballot carries: two winning candidates
    [Tags]    scope:contest    field:winning_candidates_num    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    winning_candidates_num    2    contest    winning_candidates_num    2

Zero winning candidates are published unchanged
    [Tags]    scope:contest    field:winning_candidates_num    value:0    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    winning_candidates_num    0    contest    winning_candidates_num    0

A contest without a number of winners is published with one winner
    [Tags]    scope:contest    field:winning_candidates_num    value:absent    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    winning_candidates_num    <absent>    contest    winning_candidates_num    1

An acclaimed contest is published as acclaimed and left out of the encrypted ballot
    [Tags]    scope:contest    field:is_acclaimed    value:true    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 1 candidates
    And the contest setting is_acclaimed is true
    When the voter marks nothing
    Then the published contest setting is_acclaimed should be true
    And the contest should be left out of the encrypted ballot as acclaimed

A contest that is not acclaimed is published and encoded
    [Tags]    scope:contest    field:is_acclaimed    value:false    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 1 candidates
    And the contest setting is_acclaimed is false
    When the voter marks Alice
    Then the published contest setting is_acclaimed should be false
    And the contest should count as valid
    And the ballot should be encrypted

An encrypted contest is published as encrypted
    [Tags]    scope:contest    field:is_encrypted    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    is_encrypted    true    contest    is_encrypted    true

An unencrypted contest is published as unencrypted
    [Tags]    scope:contest    field:is_encrypted    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    is_encrypted    false    contest    is_encrypted    false

A contest without an encryption flag is published as unencrypted
    [Tags]    scope:contest    field:is_encrypted    value:absent    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    is_encrypted    <absent>    contest    is_encrypted    false

The voting type text is published unchanged
    [Tags]    scope:contest    field:voting_type    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    voting_type    preferential    contest    voting_type    preferential

The published ballot carries: the contest external identifier
    [Tags]    scope:contest    field:external_id    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    external_id    council-seats-2026    contest    external_id    council-seats-2026

The published ballot carries: the contest description
    [Tags]    scope:contest    field:description    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    description    Choose up to two councillors    contest    description    Choose up to two councillors

The contest annotations are published as text values
    [Tags]    scope:contest    field:annotations    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    annotations    {"ivr:i18n": "{\\"en\\":{\\"name\\":\\"Council\\"}}"}    contest    annotations    {"ivr:i18n": "{\\"en\\":{\\"name\\":\\"Council\\"}}"}

The IVR translation annotation of a contest is published as text
    [Tags]    scope:contest.annotations    field:ivr:i18n    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    annotations    {"ivr:i18n": "{\\"fr\\":{}}"}    contest    annotations    {"ivr:i18n": "{\\"fr\\":{}}"}

A contest annotation that is not text is refused at publication
    [Tags]    scope:contest    field:annotations    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    annotations    {"ivr:i18n": {"en": {}}}    expected a string

Random tie breaking is published with the contest
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    tally_configuration    {"tie_breaking_policy": "random"}    contest    tie_breaking_policy    random

External-procedure tie breaking is published with the contest
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    tally_configuration    {"tie_breaking_policy": "external-procedure"}    contest    tie_breaking_policy    external-procedure

An unknown tie breaking policy is silently dropped at publication
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    value:unknown    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    tally_configuration    {"tie_breaking_policy": "coin-toss"}    contest    tie_breaking_policy    null

The tally configuration container is read only for its tie breaking policy
    [Tags]    scope:contest    field:tally_configuration    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    tally_configuration    {"tie_breaking_policy": "external-procedure", "note": "kept in the database only"}    contest    tie_breaking_policy    external-procedure

Allowing over-votes publishes the expanded multi-contest encoding
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    presentation.over_vote_policy    allowed-with-msg-and-alert    election    multi_contest_encoding_mode    expanded-capacity

Forbidding over-votes publishes the legacy multi-contest encoding
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:import-persistence-publication-contract
    [Template]    The contest setting is published
    presentation.over_vote_policy    not-allowed-with-msg-and-alert    election    multi_contest_encoding_mode    legacy

An unknown over-vote policy is refused at publication
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.over_vote_policy    bogus    unknown variant `bogus`

An unknown under-vote policy is refused at publication
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.under_vote_policy    warn-loudly    unknown variant `warn-loudly`

An unknown blank vote policy is refused at publication
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.blank_vote_policy    maybe    unknown variant `maybe`

An unknown invalid vote policy is refused at publication
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.invalid_vote_policy    maybe    unknown variant `maybe`

An unknown duplicated rank policy is refused at publication
    [Tags]    scope:contest.presentation    field:duplicated_rank_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.duplicated_rank_policy    ignore    unknown variant `ignore`

An unknown preference gaps policy is refused at publication
    [Tags]    scope:contest.presentation    field:preference_gaps_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.preference_gaps_policy    ignore    unknown variant `ignore`

A contest without presentation is published with permissive policies and write-ins on
    [Tags]    scope:contest    field:presentation    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation is <absent>
    When the administrator publishes the ballot
    Then the published contest presentation setting over_vote_policy should be allowed
    And the published contest presentation setting under_vote_policy should be allowed
    And the published contest presentation setting blank_vote_policy should be allowed
    And the published contest presentation setting invalid_vote_policy should be allowed
    And the published contest presentation setting allow_writeins should be true
    And the published contest presentation setting base32_writeins should be true

The published ballot carries: alphabetical candidate order
    [Tags]    scope:contest.presentation    field:candidates_order    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_order    alphabetical

The published ballot carries: custom candidate order
    [Tags]    scope:contest.presentation    field:candidates_order    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_order    custom

The published ballot carries: random candidate order
    [Tags]    scope:contest.presentation    field:candidates_order    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_order    random

An unknown candidate order is refused at publication
    [Tags]    scope:contest.presentation    field:candidates_order    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.candidates_order    by-age    unknown variant `by-age`

The published ballot carries: radio candidate selection
    [Tags]    scope:contest.presentation    field:candidates_selection_policy    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_selection_policy    radio

The published ballot carries: cumulative candidate selection
    [Tags]    scope:contest.presentation    field:candidates_selection_policy    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_selection_policy    cumulative

An unknown candidate selection policy is refused at publication
    [Tags]    scope:contest.presentation    field:candidates_selection_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.candidates_selection_policy    checkbox    unknown variant `checkbox`

The published ballot carries: square checkboxes
    [Tags]    scope:contest.presentation    field:candidates_icon_checkbox_policy    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_icon_checkbox_policy    square-checkbox

The published ballot carries: round checkboxes
    [Tags]    scope:contest.presentation    field:candidates_icon_checkbox_policy    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    candidates_icon_checkbox_policy    round-checkbox

An unknown checkbox icon is refused at publication
    [Tags]    scope:contest.presentation    field:candidates_icon_checkbox_policy    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.candidates_icon_checkbox_policy    star    unknown variant `star`

The published ballot carries: collapsible lists disabled
    [Tags]    scope:contest.presentation    field:collapsible_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    collapsible_lists    disabled

The published ballot carries: collapsible lists enabled-expanded
    [Tags]    scope:contest.presentation    field:collapsible_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    collapsible_lists    enabled-expanded

The published ballot carries: collapsible lists enabled-collapsed
    [Tags]    scope:contest.presentation    field:collapsible_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    collapsible_lists    enabled-collapsed

An unlisted collapsible lists value is published unchanged because the setting is free text
    [Tags]    scope:contest.presentation    field:collapsible_lists    value:unknown    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    collapsible_lists    sideways

The published ballot carries: checkable lists allow-selecting-candidates-and-lists
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    enable_checkable_lists    allow-selecting-candidates-and-lists

The published ballot carries: checkable lists allow-selecting-candidates
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    enable_checkable_lists    allow-selecting-candidates

The published ballot carries: checkable lists allow-selecting-lists
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    enable_checkable_lists    allow-selecting-lists

The published ballot carries: checkable lists disabled
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    enable_checkable_lists    disabled

The published ballot carries: one column
    [Tags]    scope:contest.presentation    field:columns    value:1    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    columns    1

The published ballot carries: three columns
    [Tags]    scope:contest.presentation    field:columns    value:3    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    columns    3

A negative number of columns is refused at publication
    [Tags]    scope:contest.presentation    field:columns    value:negative    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.columns    -1    invalid value: integer `-1`

The published ballot carries: two candidates per page
    [Tags]    scope:contest.presentation    field:pagination_policy    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    pagination_policy    "2"

The published ballot carries: showing points
    [Tags]    scope:contest.presentation    field:show_points    value:true    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    show_points    true

The published ballot carries: hiding points
    [Tags]    scope:contest.presentation    field:show_points    value:false    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    show_points    false

The published ballot carries: shuffling categories
    [Tags]    scope:contest.presentation    field:shuffle_categories    value:true    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    shuffle_categories    true

The published ballot carries: not shuffling categories
    [Tags]    scope:contest.presentation    field:shuffle_categories    value:false    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    shuffle_categories    false

The published ballot carries: the list of categories to shuffle
    [Tags]    scope:contest.presentation    field:shuffle_category_list    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    shuffle_category_list    ["Party A", "Party B"]

The published ballot carries: the contest position among contests
    [Tags]    scope:contest.presentation    field:sort_order    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    sort_order    5

The contest translations are published as names per language
    [Tags]    scope:contest.presentation    field:i18n    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.i18n is {"en": {"name": "Council"}, "fr": {"name": "Conseil"}}
    When the administrator publishes the ballot
    Then the published contest setting name_i18n should be {"en": "Council", "fr": "Conseil"}
    And the published contest setting name should be Council

The published ballot carries: a cumulative checkbox count
    [Tags]    scope:contest.presentation    field:cumulative_number_of_checkboxes    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    cumulative_number_of_checkboxes    3

The published ballot carries: a per-type selection limit
    [Tags]    scope:contest.presentation    field:max_selections_per_type    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    max_selections_per_type    2

The published ballot carries: base32 write-ins
    [Tags]    scope:contest.presentation    field:base32_writeins    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    base32_writeins    false

The published ballot carries: allowing write-ins
    [Tags]    scope:contest.presentation    field:allow_writeins    layer:import-persistence-publication-contract
    [Template]    The contest presentation setting is published unchanged
    allow_writeins    true

The published ballot carries: candidate type headings with their subtypes
    [Tags]    scope:contest.presentation    field:types_presentation    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.types_presentation is {"councillor": {"name": "Councillors", "name_i18n": {"fr": "Conseillers"}, "sort_order": 2, "subtypes_presentation": {"ward": {"name": "Ward seats", "name_i18n": {"fr": "Sièges de quartier"}, "sort_order": 1}}}}
    When the administrator publishes the ballot
    Then the published contest presentation setting types_presentation.councillor.name should be Councillors
    And the published contest presentation setting types_presentation.councillor.name_i18n should be {"fr": "Conseillers"}
    And the published contest presentation setting types_presentation.councillor.sort_order should be 2
    And the published contest presentation setting types_presentation.councillor.subtypes_presentation.ward.name should be Ward seats
    And the published contest presentation setting types_presentation.councillor.subtypes_presentation.ward.name_i18n should be {"fr": "Sièges de quartier"}
    And the published contest presentation setting types_presentation.councillor.subtypes_presentation.ward.sort_order should be 1

A type heading position that is not a number is refused at publication
    [Tags]    scope:contest.presentation.types_presentation    field:sort_order    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.types_presentation    {"councillor": {"sort_order": "first"}}    invalid type: string "first"

A subtype heading position that is not a number is refused at publication
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation    field:sort_order    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.types_presentation    {"councillor": {"subtypes_presentation": {"ward": {"sort_order": "first"}}}}    invalid type: string "first"

A type heading name that is not text is refused at publication
    [Tags]    scope:contest.presentation.types_presentation    field:name    layer:expected-refusal
    [Template]    The contest setting is refused at publication
    presentation.types_presentation    {"councillor": {"name": 7}}    invalid type: integer `7`

*** Keywords ***
The contest setting is published
    [Arguments]    ${path}    ${value}    ${part}    ${published path}    ${expected}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting ${path} is ${value}
    When the administrator publishes the ballot
    Then publication should succeed
    And the published ${part} setting ${published path} should be ${expected}

The contest presentation setting is published unchanged
    [Arguments]    ${field}    ${value}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.${field} is ${value}
    When the administrator publishes the ballot
    Then the published contest presentation setting ${field} should be ${value}

The contest setting is refused at publication
    [Arguments]    ${path}    ${value}    ${reason}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting ${path} is ${value}
    When the administrator publishes the ballot
    Then publication should be refused because ${reason}
