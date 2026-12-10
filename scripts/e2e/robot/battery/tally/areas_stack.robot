# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Area settings as stored after import and as published in each area's ballot style.
...
...              Areas are authored in the import document; publication builds one ballot style per
...              area (packages/sequent-core/src/ballot_style.rs:122-161), which is read back here.
...              What the tally does with these settings is in family_count.robot,
...              area_settings_count.robot and family_stack.robot.
Library          TallyStack.py
Test Teardown    Remove the local fixture and CLI session
Test Tags        lane-stack

*** Test Cases ***
The stored area keeps its imported name, description, type and labels
    [Tags]    scope:area    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the area North setting "type" is ward
    And the area North setting "labels" is {"district": "north"}
    When the administrator imports the election event
    Then the stored area North has    name=North    description=North ward    type=ward
    ...    labels={"district": "north"}    parent=null

The stored child areas keep their parent area
    [Tags]    scope:area    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South are children of Region
    When the administrator imports the election event
    Then the stored area North has    parent=Region
    And the stored area South has    parent=Region
    And the stored area Region has    parent=null

The stored area links keep the contest and each area's published ballot style carries it
    [Tags]    scope:area    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    When the administrator imports the election event
    And the administrator publishes the ballot after the key ceremony
    Then the stored contest links to the areas    North    South
    And the ballot style published for North has "contests.0.id" is the mayoral contest
    And the ballot style published for South has "contests.0.id" is the mayoral contest

The stored area keeps its tally settings and its published ballot style carries them
    [Tags]    scope:area.annotations    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the area North setting "annotations" is {"weight": 3, "tally_operation": "process-ballots-all"}
    And the area South setting "annotations" is {"tally_operation": "skip-candidate-results"}
    When the administrator imports the election event
    And the administrator publishes the ballot after the key ceremony
    Then the stored area North has    annotations={"weight": 3, "tally_operation": "process-ballots-all"}
    And the ballot style published for North has "area_annotations.weight" 3
    And the ballot style published for North has "area_annotations.tally_operation" "process-ballots-all"
    And the ballot style published for South has "area_annotations.weight" null
    And the ballot style published for South has "area_annotations.tally_operation" "skip-candidate-results"

The published ballot style of each area carries its own early voting choice
    [Tags]    scope:area.presentation    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the area North setting "presentation.allow_early_voting" is allow_early_voting
    And the area South setting "presentation.allow_early_voting" is no_early_voting
    When the administrator imports the election event
    And the administrator publishes the ballot after the key ceremony
    Then the stored area North has    presentation={"allow_early_voting": "allow_early_voting"}
    And the ballot style published for North has "area_presentation.allow_early_voting" "allow_early_voting"
    And the ballot style published for South has "area_presentation.allow_early_voting" "no_early_voting"

The published ballot style carries the legacy multi-contest encoding when the contest refuses over-votes
    [Tags]    scope:published_style    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the contest setting "presentation.over_vote_policy" is not-allowed-with-msg-and-disable
    When the administrator imports the election event
    And the administrator publishes the ballot after the key ceremony
    Then the ballot style published for North has "multi_contest_encoding_mode" "legacy"

The published ballot style carries the expanded-capacity multi-contest encoding when the contest allows over-votes
    [Tags]    scope:published_style    layer:import-persistence-publication-contract
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the contest setting "presentation.over_vote_policy" is allowed
    When the administrator imports the election event
    And the administrator publishes the ballot after the key ceremony
    Then the ballot style published for North has "multi_contest_encoding_mode" "expanded-capacity"

*** Keywords ***
The administrator publishes the ballot after the key ceremony
    The trustees complete the automatic key ceremony
    The administrator publishes the ballot

The ballot style published for ${area} has "${path}" is the mayoral contest
    ${contest}=    Get the stored mayoral contest id
    The ballot style published for ${area} has "${path}" "${contest}"
