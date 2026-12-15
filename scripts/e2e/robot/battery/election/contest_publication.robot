# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Which contest settings the ballot style builder carries into the
...              ballot style voters download, and which values it refuses.
...
...              create_ballot_style contract: the contest record of the battery fixture is
...              changed, sequent-core create_ballot_style (the function windmill calls per
...              election and area) builds the ballot style, and the case reads the value
...              back from it. It is not an observation of what the portal shows.
...              windmill's publication service is not run: it also adds the contests of
...              ancestor areas, refuses packed ballots over the size limit, checks the
...              slates of every published election and strips datafix annotations
...              (windmill services/ballot_styles/ballot_style.rs); election_stack.robot
...              covers publication on the stack.
Resource         election.resource
Test Tags        lane-core

*** Test Cases ***
The ballot style carries plurality-at-large as the contest's counting method
    [Tags]    scope:contest    field:counting_algorithm    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    counting_algorithm    plurality-at-large    contest    counting_algorithm    plurality-at-large

The ballot style carries instant-runoff as the contest's counting method
    [Tags]    scope:contest    field:counting_algorithm    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    counting_algorithm    instant-runoff    contest    counting_algorithm    instant-runoff

An unknown counting method is refused by the ballot style builder
    [Tags]    scope:contest    field:counting_algorithm    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    counting_algorithm    bogus    Error parsing CountingAlgorithm

A contest without a counting method is refused by the ballot style builder
    [Tags]    scope:contest    field:counting_algorithm    value:absent    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    counting_algorithm    <absent>    Error parsing CountingAlgorithm

The ballot style carries two winning candidates
    [Tags]    scope:contest    field:winning_candidates_num    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    winning_candidates_num    2    contest    winning_candidates_num    2

The ballot style carries zero winning candidates unchanged
    [Tags]    scope:contest    field:winning_candidates_num    value:0    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    winning_candidates_num    0    contest    winning_candidates_num    0

The ballot style carries a contest without a number of winners with one winner
    [Tags]    scope:contest    field:winning_candidates_num    value:absent    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    winning_candidates_num    <absent>    contest    winning_candidates_num    1

The ballot style marks an acclaimed contest and encryption leaves it out
    [Tags]    scope:contest    field:is_acclaimed    value:true    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 1 candidates
    And the contest setting is_acclaimed is true
    When the voter marks nothing
    Then the ballot style contest setting is_acclaimed should be true
    And the contest should be left out of the encrypted ballot as acclaimed

A contest that is not acclaimed stays in the ballot style and is encoded
    [Tags]    scope:contest    field:is_acclaimed    value:false    layer:core-library
    Given A council contest with permissive policies where voters choose between 0 and 1 candidates
    And the contest setting is_acclaimed is false
    When the voter marks Alice
    Then the ballot style contest setting is_acclaimed should be false
    And the contest should count as valid
    And the ballot should be encrypted

The ballot style carries an encrypted contest as encrypted
    [Tags]    scope:contest    field:is_encrypted    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    is_encrypted    true    contest    is_encrypted    true

The ballot style carries an unencrypted contest as unencrypted
    [Tags]    scope:contest    field:is_encrypted    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    is_encrypted    false    contest    is_encrypted    false

The ballot style carries a contest without an encryption flag as unencrypted
    [Tags]    scope:contest    field:is_encrypted    value:absent    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    is_encrypted    <absent>    contest    is_encrypted    false

The ballot style carries the voting type text unchanged
    [Tags]    scope:contest    field:voting_type    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    voting_type    preferential    contest    voting_type    preferential

The ballot style carries the contest external identifier
    [Tags]    scope:contest    field:external_id    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    external_id    council-seats-2026    contest    external_id    council-seats-2026

The ballot style carries the contest description
    [Tags]    scope:contest    field:description    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    description    Choose up to two councillors    contest    description    Choose up to two councillors

The ballot style carries the contest annotations as text values
    [Tags]    scope:contest    field:annotations    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    annotations    {"ivr:i18n": "{\\"en\\":{\\"name\\":\\"Council\\"}}"}    contest    annotations    {"ivr:i18n": "{\\"en\\":{\\"name\\":\\"Council\\"}}"}

The ballot style carries the IVR translation annotation of a contest as text
    [Tags]    scope:contest.annotations    field:ivr:i18n    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    annotations    {"ivr:i18n": "{\\"fr\\":{}}"}    contest    annotations    {"ivr:i18n": "{\\"fr\\":{}}"}

A contest annotation that is not text is refused by the ballot style builder
    [Tags]    scope:contest    field:annotations    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    annotations    {"ivr:i18n": {"en": {}}}    expected a string

The ballot style carries random tie breaking with the contest
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    tally_configuration    {"tie_breaking_policy": "random"}    contest    tie_breaking_policy    random

The ballot style carries external-procedure tie breaking with the contest
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    tally_configuration    {"tie_breaking_policy": "external-procedure"}    contest    tie_breaking_policy    external-procedure

An unknown tie breaking policy is silently dropped by the ballot style builder
    [Documentation]    The builder reads the policy with .ok() (sequent-core ballot_style.rs:323-330);
    ...    on the OVCS stack the import check refuses the value first (import_check_stack.robot).
    [Tags]    scope:contest.tally_configuration    field:tie_breaking_policy    value:unknown    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    tally_configuration    {"tie_breaking_policy": "coin-toss"}    contest    tie_breaking_policy    null

The tally configuration container is read only for its tie breaking policy
    [Tags]    scope:contest    field:tally_configuration    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    tally_configuration    {"tie_breaking_policy": "external-procedure", "note": "kept in the database only"}    contest    tie_breaking_policy    external-procedure

Allowing over-votes gives the ballot style the expanded multi-contest encoding
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    presentation.over_vote_policy    allowed-with-msg-and-alert    election    multi_contest_encoding_mode    expanded-capacity

Forbidding over-votes gives the ballot style the legacy multi-contest encoding
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style carries the contest setting
    presentation.over_vote_policy    not-allowed-with-msg-and-alert    election    multi_contest_encoding_mode    legacy

An unknown over-vote policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:over_vote_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.over_vote_policy    bogus    unknown variant `bogus`

An unknown under-vote policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:under_vote_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.under_vote_policy    warn-loudly    unknown variant `warn-loudly`

An unknown blank vote policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:blank_vote_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.blank_vote_policy    maybe    unknown variant `maybe`

An unknown invalid vote policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:invalid_vote_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.invalid_vote_policy    maybe    unknown variant `maybe`

An unknown duplicated rank policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:duplicated_rank_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.duplicated_rank_policy    ignore    unknown variant `ignore`

An unknown preference gaps policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:preference_gaps_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.preference_gaps_policy    ignore    unknown variant `ignore`

The ballot style gives a contest without presentation permissive policies and write-ins
    [Tags]    scope:contest    field:presentation    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation is <absent>
    When the ballot style is built
    Then the ballot style contest presentation setting over_vote_policy should be allowed
    And the ballot style contest presentation setting under_vote_policy should be allowed
    And the ballot style contest presentation setting blank_vote_policy should be allowed
    And the ballot style contest presentation setting invalid_vote_policy should be allowed
    And the ballot style contest presentation setting allow_writeins should be true
    And the ballot style contest presentation setting base32_writeins should be true

The ballot style carries the list candidate layout
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    value:list    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_layout    list

The ballot style carries the paper grid candidate layout
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    value:paper-grid    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_layout    paper-grid

The ballot style writes no candidate layout for a contest without one
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    value:absent    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.candidates_layout is <absent>
    When the ballot style is built
    Then the ballot style contest presentation setting candidates_layout should be <absent>

An unknown candidate layout is refused by the ballot style builder
    [Tags]    product:ovcs    scope:contest.presentation    field:candidates_layout    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.candidates_layout    grid    unknown variant `grid`

The ballot style carries alphabetical candidate order
    [Tags]    scope:contest.presentation    field:candidates_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_order    alphabetical

The ballot style carries custom candidate order
    [Tags]    scope:contest.presentation    field:candidates_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_order    custom

The ballot style carries random candidate order
    [Tags]    scope:contest.presentation    field:candidates_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_order    random

An unknown candidate order is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:candidates_order    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.candidates_order    by-age    unknown variant `by-age`

The ballot style carries radio candidate selection
    [Tags]    scope:contest.presentation    field:candidates_selection_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_selection_policy    radio

The ballot style carries cumulative candidate selection
    [Tags]    scope:contest.presentation    field:candidates_selection_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_selection_policy    cumulative

An unknown candidate selection policy is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:candidates_selection_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.candidates_selection_policy    checkbox    unknown variant `checkbox`

The ballot style carries square checkboxes
    [Tags]    scope:contest.presentation    field:candidates_icon_checkbox_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_icon_checkbox_policy    square-checkbox

The ballot style carries round checkboxes
    [Tags]    scope:contest.presentation    field:candidates_icon_checkbox_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    candidates_icon_checkbox_policy    round-checkbox

An unknown checkbox icon is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:candidates_icon_checkbox_policy    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.candidates_icon_checkbox_policy    star    unknown variant `star`

The ballot style carries collapsible lists disabled
    [Tags]    scope:contest.presentation    field:collapsible_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    collapsible_lists    disabled

The ballot style carries collapsible lists enabled-expanded
    [Tags]    scope:contest.presentation    field:collapsible_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    collapsible_lists    enabled-expanded

The ballot style carries collapsible lists enabled-collapsed
    [Tags]    scope:contest.presentation    field:collapsible_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    collapsible_lists    enabled-collapsed

The ballot style keeps an unlisted collapsible lists value because the setting is free text
    [Documentation]    ContestPresentation.collapsible_lists is an Option<String> (sequent-core
    ...    ballot.rs:2083); on the OVCS stack the import check refuses the value first
    ...    (import_check_stack.robot).
    [Tags]    scope:contest.presentation    field:collapsible_lists    value:unknown    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    collapsible_lists    sideways

The ballot style carries checkable lists allow-selecting-candidates-and-lists
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    enable_checkable_lists    allow-selecting-candidates-and-lists

The ballot style carries checkable lists allow-selecting-candidates
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    enable_checkable_lists    allow-selecting-candidates

The ballot style carries checkable lists allow-selecting-lists
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    enable_checkable_lists    allow-selecting-lists

The ballot style carries checkable lists disabled
    [Tags]    scope:contest.presentation    field:enable_checkable_lists    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    enable_checkable_lists    disabled

The ballot style carries one column
    [Tags]    scope:contest.presentation    field:columns    value:1    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    columns    1

The ballot style carries three columns
    [Tags]    scope:contest.presentation    field:columns    value:3    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    columns    3

A negative number of columns is refused by the ballot style builder
    [Tags]    scope:contest.presentation    field:columns    value:negative    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.columns    -1    invalid value: integer `-1`

The ballot style carries two candidates per page
    [Tags]    scope:contest.presentation    field:pagination_policy    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    pagination_policy    "2"

The ballot style carries showing points
    [Tags]    scope:contest.presentation    field:show_points    value:true    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    show_points    true

The ballot style carries hiding points
    [Tags]    scope:contest.presentation    field:show_points    value:false    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    show_points    false

The ballot style carries shuffling categories
    [Tags]    scope:contest.presentation    field:shuffle_categories    value:true    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    shuffle_categories    true

The ballot style carries not shuffling categories
    [Tags]    scope:contest.presentation    field:shuffle_categories    value:false    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    shuffle_categories    false

The ballot style carries the list of categories to shuffle
    [Tags]    scope:contest.presentation    field:shuffle_category_list    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    shuffle_category_list    ["Party A", "Party B"]

The ballot style carries the contest position among contests
    [Tags]    scope:contest.presentation    field:sort_order    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    sort_order    5

The ballot style carries the contest translations as names per language
    [Tags]    scope:contest.presentation    field:i18n    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.i18n is {"en": {"name": "Council"}, "fr": {"name": "Conseil"}}
    When the ballot style is built
    Then the ballot style contest setting name_i18n should be {"en": "Council", "fr": "Conseil"}
    And the ballot style contest setting name should be Council

The ballot style carries a cumulative checkbox count
    [Tags]    scope:contest.presentation    field:cumulative_number_of_checkboxes    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    cumulative_number_of_checkboxes    3

The ballot style carries a per-type selection limit
    [Tags]    scope:contest.presentation    field:max_selections_per_type    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    max_selections_per_type    2

The ballot style carries base32 write-ins
    [Tags]    scope:contest.presentation    field:base32_writeins    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    base32_writeins    false

The ballot style carries allowing write-ins
    [Tags]    scope:contest.presentation    field:allow_writeins    layer:import-persistence-publication-contract
    [Template]    The ballot style keeps the contest presentation setting unchanged
    allow_writeins    true

The ballot style carries candidate type headings with their subtypes
    [Tags]    scope:contest.presentation    field:types_presentation    layer:import-persistence-publication-contract
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.types_presentation is {"councillor": {"name": "Councillors", "name_i18n": {"fr": "Conseillers"}, "sort_order": 2, "subtypes_presentation": {"ward": {"name": "Ward seats", "name_i18n": {"fr": "Sièges de quartier"}, "sort_order": 1}}}}
    When the ballot style is built
    Then the ballot style contest presentation setting types_presentation.councillor.name should be Councillors
    And the ballot style contest presentation setting types_presentation.councillor.name_i18n should be {"fr": "Conseillers"}
    And the ballot style contest presentation setting types_presentation.councillor.sort_order should be 2
    And the ballot style contest presentation setting types_presentation.councillor.subtypes_presentation.ward.name should be Ward seats
    And the ballot style contest presentation setting types_presentation.councillor.subtypes_presentation.ward.name_i18n should be {"fr": "Sièges de quartier"}
    And the ballot style contest presentation setting types_presentation.councillor.subtypes_presentation.ward.sort_order should be 1

A type heading position that is not a number is refused by the ballot style builder
    [Tags]    scope:contest.presentation.types_presentation    field:sort_order    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.types_presentation    {"councillor": {"sort_order": "first"}}    invalid type: string "first"

A subtype heading position that is not a number is refused by the ballot style builder
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation    field:sort_order    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.types_presentation    {"councillor": {"subtypes_presentation": {"ward": {"sort_order": "first"}}}}    invalid type: string "first"

A type heading name that is not text is refused by the ballot style builder
    [Tags]    scope:contest.presentation.types_presentation    field:name    layer:expected-refusal
    [Template]    The ballot style builder refuses the contest setting
    presentation.types_presentation    {"councillor": {"name": 7}}    invalid type: integer `7`

*** Keywords ***
The ballot style carries the contest setting
    [Arguments]    ${path}    ${value}    ${part}    ${published path}    ${expected}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting ${path} is ${value}
    When the ballot style is built
    Then building the ballot style should succeed
    And the ballot style ${part} setting ${published path} should be ${expected}

The ballot style keeps the contest presentation setting unchanged
    [Arguments]    ${field}    ${value}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting presentation.${field} is ${value}
    When the ballot style is built
    Then the ballot style contest presentation setting ${field} should be ${value}

The ballot style builder refuses the contest setting
    [Arguments]    ${path}    ${value}    ${reason}
    Given A council contest with permissive policies where voters choose between 0 and 2 candidates
    And the contest setting ${path} is ${value}
    When the ballot style is built
    Then building the ballot style should be refused because ${reason}
