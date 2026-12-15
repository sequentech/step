# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits the contest's Data form in the release admin portal, in a
...              real browser: reaches it through the sidebar's event tree, chooses a value with the
...              form's own control, saves, leaves the form and opens it again, sees the value, then
...              publishes and the product's ballot style carries it.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Template    The administrator chooses a contest policy in the form
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring    scope:contest.presentation

*** Keywords ***
The administrator chooses a contest policy in the form
    [Arguments]    ${setting}    ${start}    ${value}
    Given the election event is imported with contest setting "presentation.${setting}" as "${start}"
    When the administrator opens the contest data form
    And the administrator chooses "${value}" for "presentation.${setting}"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "${value}" for "presentation.${setting}"
    And the stored contest setting "presentation.${setting}" should be "${value}"
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.presentation.${setting}" should be "${value}"

*** Test Cases ***                                                                     SETTING              START          VALUE
The administrator allows under-votes in the contest form
    [Tags]    pr
    under_vote_policy    warn    allowed
The administrator sets an under-vote warning in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn
The administrator sets an under-vote warning only in review in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn-only-in-review
The administrator sets an under-vote warning with an alert in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn-and-alert
The administrator sets an under-vote warning with confirmation in review in the contest form
    [Tags]    nightly
    under_vote_policy    allowed    warn-and-confirm-in-review
The administrator sets random candidate order in the contest form
    [Tags]    nightly
    candidates_order    alphabetical    random
The administrator sets the custom candidate order in the contest form
    [Tags]    nightly
    candidates_order    random    custom
The administrator sets alphabetical candidate order in the contest form
    [Tags]    pr
    candidates_order    random    alphabetical
The administrator lays out the candidates as a paper grid in the contest form
    [Tags]    pr    product:ovcs
    candidates_layout    list    paper-grid
The administrator lays out the candidates as a list in the contest form
    [Tags]    nightly    product:ovcs
    candidates_layout    paper-grid    list

The administrator sets the contest's ballot checks to warnings in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.presentation.invalid_vote_policy=allowed
    ...    contest.presentation.blank_vote_policy=allowed
    ...    contest.presentation.over_vote_policy=not-allowed-with-msg-and-disable
    ...    contest.presentation.enable_checkable_lists=allow-selecting-candidates-and-lists
    ...    contest.presentation.collapsible_lists=disabled
    ...    contest.presentation.candidates_icon_checkbox_policy=square-checkbox
    ...    contest.is_acclaimed=false
    ...    contest.presentation.allow_writeins=false
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    presentation.invalid_vote_policy=warn
    ...    presentation.blank_vote_policy=warn
    ...    presentation.over_vote_policy=allowed
    ...    presentation.enable_checkable_lists=disabled
    ...    presentation.collapsible_lists=enabled-expanded
    ...    presentation.candidates_icon_checkbox_policy=round-checkbox
    ...    is_acclaimed=true
    ...    presentation.allow_writeins=true
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.invalid_vote_policy=warn
    ...    presentation.blank_vote_policy=warn
    ...    presentation.over_vote_policy=allowed
    ...    presentation.enable_checkable_lists=disabled
    ...    presentation.collapsible_lists=enabled-expanded
    ...    presentation.candidates_icon_checkbox_policy=round-checkbox
    ...    is_acclaimed=true
    ...    presentation.allow_writeins=true
    And the stored contest settings should be    presentation.invalid_vote_policy="warn"
    ...    presentation.blank_vote_policy="warn"
    ...    presentation.over_vote_policy="allowed"
    ...    presentation.enable_checkable_lists="disabled"
    ...    presentation.collapsible_lists="enabled-expanded"
    ...    presentation.candidates_icon_checkbox_policy="round-checkbox"
    ...    is_acclaimed=true
    ...    presentation.allow_writeins=true

The administrator sets the contest's ballot checks to review warnings in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.presentation.invalid_vote_policy=warn
    ...    contest.presentation.blank_vote_policy=warn
    ...    contest.presentation.over_vote_policy=allowed
    ...    contest.presentation.enable_checkable_lists=disabled
    ...    contest.presentation.collapsible_lists=enabled-expanded
    ...    contest.presentation.candidates_icon_checkbox_policy=round-checkbox
    ...    contest.is_acclaimed=true
    ...    contest.presentation.allow_writeins=true
    ...    candidate:Carol.presentation.is_write_in=true
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    presentation.invalid_vote_policy=warn-invalid-implicit-and-explicit
    ...    presentation.blank_vote_policy=warn-only-in-review
    ...    presentation.over_vote_policy=allowed-with-msg
    ...    presentation.enable_checkable_lists=allow-selecting-candidates
    ...    presentation.collapsible_lists=enabled-collapsed
    ...    presentation.candidates_icon_checkbox_policy=square-checkbox
    ...    is_acclaimed=false
    ...    presentation.allow_writeins=false
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.invalid_vote_policy=warn-invalid-implicit-and-explicit
    ...    presentation.blank_vote_policy=warn-only-in-review
    ...    presentation.over_vote_policy=allowed-with-msg
    ...    presentation.enable_checkable_lists=allow-selecting-candidates
    ...    presentation.collapsible_lists=enabled-collapsed
    ...    presentation.candidates_icon_checkbox_policy=square-checkbox
    ...    is_acclaimed=false
    ...    presentation.allow_writeins=false
    And the stored contest settings should be    presentation.invalid_vote_policy="warn-invalid-implicit-and-explicit"
    ...    presentation.blank_vote_policy="warn-only-in-review"
    ...    presentation.over_vote_policy="allowed-with-msg"
    ...    presentation.enable_checkable_lists="allow-selecting-candidates"
    ...    presentation.collapsible_lists="enabled-collapsed"
    ...    presentation.candidates_icon_checkbox_policy="square-checkbox"
    ...    is_acclaimed=false
    ...    presentation.allow_writeins=false

The administrator sets the contest's ballot checks to refusals in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.presentation.invalid_vote_policy=warn-invalid-implicit-and-explicit
    ...    contest.presentation.blank_vote_policy=warn-only-in-review
    ...    contest.presentation.over_vote_policy=allowed-with-msg
    ...    contest.presentation.enable_checkable_lists=allow-selecting-candidates
    ...    contest.presentation.collapsible_lists=enabled-collapsed
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    presentation.invalid_vote_policy=not-allowed
    ...    presentation.blank_vote_policy=not-allowed
    ...    presentation.over_vote_policy=allowed-with-msg-and-alert
    ...    presentation.enable_checkable_lists=allow-selecting-lists
    ...    presentation.collapsible_lists=disabled
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.invalid_vote_policy=not-allowed
    ...    presentation.blank_vote_policy=not-allowed
    ...    presentation.over_vote_policy=allowed-with-msg-and-alert
    ...    presentation.enable_checkable_lists=allow-selecting-lists
    ...    presentation.collapsible_lists=disabled
    And the stored contest settings should be    presentation.invalid_vote_policy="not-allowed"
    ...    presentation.blank_vote_policy="not-allowed"
    ...    presentation.over_vote_policy="allowed-with-msg-and-alert"
    ...    presentation.enable_checkable_lists="allow-selecting-lists"
    ...    presentation.collapsible_lists="disabled"

The administrator sets exclusive explicit invalid votes and over-vote alerts in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.presentation.invalid_vote_policy=not-allowed
    ...    contest.presentation.blank_vote_policy=not-allowed
    ...    contest.presentation.over_vote_policy=allowed-with-msg-and-alert
    ...    contest.presentation.enable_checkable_lists=allow-selecting-lists
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    presentation.invalid_vote_policy=allowed-with-exclusive-explicit
    ...    presentation.blank_vote_policy=allowed
    ...    presentation.over_vote_policy=not-allowed-with-msg-and-alert
    ...    presentation.enable_checkable_lists=allow-selecting-candidates-and-lists
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.invalid_vote_policy=allowed-with-exclusive-explicit
    ...    presentation.blank_vote_policy=allowed
    ...    presentation.over_vote_policy=not-allowed-with-msg-and-alert
    ...    presentation.enable_checkable_lists=allow-selecting-candidates-and-lists
    And the stored contest settings should be    presentation.invalid_vote_policy="allowed-with-exclusive-explicit"
    ...    presentation.blank_vote_policy="allowed"
    ...    presentation.over_vote_policy="not-allowed-with-msg-and-alert"
    ...    presentation.enable_checkable_lists="allow-selecting-candidates-and-lists"

The administrator counts the contest by instant runoff with strict ranking checks in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.counting_algorithm=plurality-at-large
    ...    contest.tally_configuration.tie_breaking_policy=random
    ...    contest.presentation.duplicated_rank_policy=allowed-warn-and-dialog
    ...    contest.presentation.preference_gaps_policy=allowed-warn-and-dialog
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    counting_algorithm=instant-runoff
    ...    tally_configuration.tie_breaking_policy=external-procedure
    ...    presentation.duplicated_rank_policy=not-allowed-warn-and-dialog
    ...    presentation.preference_gaps_policy=not-allowed-warn-and-dialog
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    counting_algorithm=instant-runoff
    ...    tally_configuration.tie_breaking_policy=external-procedure
    ...    presentation.duplicated_rank_policy=not-allowed-warn-and-dialog
    ...    presentation.preference_gaps_policy=not-allowed-warn-and-dialog
    And the stored contest settings should be    counting_algorithm="instant-runoff"
    ...    tally_configuration.tie_breaking_policy="external-procedure"
    ...    presentation.duplicated_rank_policy="not-allowed-warn-and-dialog"
    ...    presentation.preference_gaps_policy="not-allowed-warn-and-dialog"

The administrator relaxes the instant runoff ranking checks in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.counting_algorithm=instant-runoff    contest.voting_type=preferential
    ...    contest.tally_configuration.tie_breaking_policy=external-procedure
    ...    contest.presentation.duplicated_rank_policy=not-allowed-warn-and-dialog
    ...    contest.presentation.preference_gaps_policy=not-allowed-warn-and-dialog
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    tally_configuration.tie_breaking_policy=random
    ...    presentation.duplicated_rank_policy=allowed-warn-and-dialog
    ...    presentation.preference_gaps_policy=allowed-warn-and-dialog
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    tally_configuration.tie_breaking_policy=random
    ...    presentation.duplicated_rank_policy=allowed-warn-and-dialog
    ...    presentation.preference_gaps_policy=allowed-warn-and-dialog
    And the stored contest settings should be    tally_configuration.tie_breaking_policy="random"
    ...    presentation.duplicated_rank_policy="allowed-warn-and-dialog"
    ...    presentation.preference_gaps_policy="allowed-warn-and-dialog"

The administrator counts the contest by plurality again and allows invalid votes in one save
    [Documentation]    Each setting is changed with the control the contest form binds to it
    ...                (Contest/EditContestDataForm.tsx:714-731, :754-762, :844-958) and saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.counting_algorithm=instant-runoff    contest.voting_type=preferential
    ...    contest.presentation.invalid_vote_policy=allowed-with-exclusive-explicit
    ...    contest.presentation.over_vote_policy=not-allowed-with-msg-and-alert
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator sets in the form    counting_algorithm=plurality-at-large
    ...    presentation.invalid_vote_policy=allowed
    ...    presentation.over_vote_policy=not-allowed-with-msg-and-disable
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    counting_algorithm=plurality-at-large
    ...    presentation.invalid_vote_policy=allowed
    ...    presentation.over_vote_policy=not-allowed-with-msg-and-disable
    And the stored contest settings should be    counting_algorithm="plurality-at-large"
    ...    presentation.invalid_vote_policy="allowed"
    ...    presentation.over_vote_policy="not-allowed-with-msg-and-disable"

The administrator writes the contest's identifiers and vote limits in the contest form
    [Documentation]    Text and number fields of the contest form (Contest/EditContestDataForm.tsx:685-688, :764-803,
    ...                :859-863, :951-954), saved once.
    [Tags]    nightly
    [Template]    NONE
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    contest.min_votes=1
    ...    contest.max_votes=1
    ...    contest.winning_candidates_num=1
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the contest data form
    And the administrator writes "robot-contest-external-1" in "external_id"
    And the administrator writes "0" in "min_votes"
    And the administrator writes "2" in "max_votes"
    And the administrator writes "2" in "winning_candidates_num"
    And the administrator writes "2" in "presentation.columns"
    And the administrator writes "1" in "presentation.max_selections_per_type"
    And the administrator writes "robot-pages" in "presentation.pagination_policy"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-contest-external-1" for "external_id"
    And the form should show "0" for "min_votes"
    And the form should show "2" for "max_votes"
    And the form should show "2" for "winning_candidates_num"
    And the form should show "2" for "presentation.columns"
    And the form should show "1" for "presentation.max_selections_per_type"
    And the form should show "robot-pages" for "presentation.pagination_policy"
    And the stored contest setting "external_id" should be "robot-contest-external-1"
    And the stored contest setting "min_votes" should be 0
    And the stored contest setting "max_votes" should be 2
    And the stored contest setting "winning_candidates_num" should be 2
    And the stored contest setting "presentation.columns" should be 2
    And the stored contest setting "presentation.max_selections_per_type" should be 1
    And the stored contest setting "presentation.pagination_policy" should be "robot-pages"
