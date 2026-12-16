# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The counting algorithms CountingAlgType declares and velvet does not count, as complete
...              elections on the isolated stack.
...
...              sequent-core declares ten counting algorithms
...              (packages/sequent-core/src/types/ceremonies.rs CountingAlgType). Velvet counts only
...              plurality-at-large and instant-runoff and answers every other one with
...              TallyTypeNotImplemented (packages/velvet/src/pipes/do_tally/tally.rs). Neither
...              product line refuses them earlier: the import, the publication of the ballot and the
...              vote accept a contest counted by any of them (on OVCS the import check only asks a
...              ranked algorithm for a preferential contest, sequent-core election_config/validate.rs).
...              So each case holds a whole election and observes the refusal where it happens: the
...              tally is held, its execution log names TallyTypeNotImplemented and the algorithm,
...              and no results are stored. The accepted counterparts are the plurality and instant
...              runoff elections of family_stack.robot. Hand count as in fixed_intention.resource;
...              every voter marks their first preference.
Resource         fixed_intention.resource
Library          TallyStack
Test Template    The tally of a contest counted by an algorithm velvet does not implement is held
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     45 minutes
Test Tags        lane-stack    scope:contest    field:counting_algorithm    expected-refusal    layer:expected-refusal

*** Test Cases ***                                                  ALGORITHM           VOTING TYPE
A contest counted by borda-nauru holds the tally without results    borda-nauru         preferential
A contest counted by borda holds the tally without results          borda               preferential
A contest counted by borda-mas-madrid holds the tally without results    borda-mas-madrid    preferential
A contest counted by pairwise-beta holds the tally without results    pairwise-beta       preferential
A contest counted by desborda3 holds the tally without results      desborda3           preferential
A contest counted by desborda2 holds the tally without results      desborda2           preferential
A contest counted by desborda holds the tally without results       desborda            preferential
A contest counted by cumulative holds the tally without results     cumulative          non-preferential

*** Keywords ***
The tally of a contest counted by an algorithm velvet does not implement is held
    [Arguments]    ${algorithm}    ${ranking}
    Given a synthetic mayoral election counted by ${algorithm}
    And the contest setting "voting_type" is "${ranking}"
    IF    $ranking == 'preferential'
        And the contest setting "max_votes" is 3
    END
    And the areas North and South stand side by side
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the administrator imports the election event
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the administrator sets online voting to OPEN
    And every voter casts their preference
    And the administrator closes voting and starts the tally
    Then the tally is held with a log mentioning "TallyTypeNotImplemented(\\"${algorithm}\\")"
    And the tally stores no results
