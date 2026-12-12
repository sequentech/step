# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    One voter's fixed intention against five election access settings.
Library          ../common/BatteryElection.py

*** Keywords ***
An election with these access settings
    [Arguments]    ${limit}    ${online}    ${grace}    ${period end}    ${report}
    Given a synthetic election event with 1 eligible voters
    And the election setting "num_allowed_revotes" is ${limit}
    And the election setting "voting_channels.online" is ${online}
    And the election setting "presentation.grace_period_policy" is ${grace}
    And the election setting "presentation.grace_period_secs" is 600
    And the election setting "presentation.voting_period_end" is ${period end}
    And the election setting "presentation.initialization_report_policy" is ${report}
    When the administrator imports the election event
    Then the stored election settings should be
    ...    num_allowed_revotes=${limit}
    ...    voting_channels.online=${online}
    ...    presentation.grace_period_policy="${grace}"
    ...    presentation.grace_period_secs=600
    ...    presentation.voting_period_end="${period end}"
    ...    presentation.initialization_report_policy="${report}"
    And the effective configuration is recorded in the log

The published ballot carries these access settings
    [Arguments]    ${limit}    ${grace}    ${period end}    ${report}
    When the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    Then the published ballot style settings should be
    ...    num_allowed_revotes=${limit}
    ...    election_presentation.grace_period_policy="${grace}"
    ...    election_presentation.voting_period_end="${period end}"
    ...    election_presentation.initialization_report_policy="${report}"

The voter's access attempts end as
    [Documentation]    The fixed intention: the voter signs in while the election is being
    ...                opened, votes Alice, changes to Bob, and after the administrator
    ...                closes the election tries Carol from the same session.
    [Arguments]    ${limit}    ${online}    ${opening}    ${alice}    ${bob}    ${closing}    ${carol}    ${stored}
    When the administrator tries to set online voting of the election to OPEN
    Then the status change outcome should be ${opening}
    IF    $opening == 'accepted'
        And the stored online voting status of the election should be OPEN
    ELSE
        And the stored online voting status of the election should be NOT_STARTED
    END
    When voter 1 signs in
    Then the ballot voter 1 receives should show "num_allowed_revotes" as ${limit}
    And the ballot voter 1 receives should show "voting_channels.online" as ${online}
    When voter 1 tries to cast a ballot for Alice
    Then the ballot outcome should be ${alice}
    When voter 1 tries to cast a ballot for Bob
    Then the ballot outcome should be ${bob}
    When the administrator tries to set online voting of the election to CLOSED
    Then the status change outcome should be ${closing}
    IF    $closing == 'accepted'
        And the stored online voting status of the election should be CLOSED
    ELSE IF    $opening == 'accepted'
        And the stored online voting status of the election should be OPEN
    ELSE
        And the stored online voting status of the election should be NOT_STARTED
    END
    When voter 1 tries to cast a ballot for Carol
    Then the ballot outcome should be ${carol}
    And voter 1 should have ${stored} stored ballots

Access row
    [Arguments]    ${limit}    ${online}    ${grace}    ${period end}    ${report}
    ...    ${opening}    ${alice}    ${bob}    ${closing}    ${carol}    ${stored}
    An election with these access settings    ${limit}    ${online}    ${grace}    ${period end}    ${report}
    The published ballot carries these access settings    ${limit}    ${grace}    ${period end}    ${report}
    The voter's access attempts end as    ${limit}    ${online}    ${opening}    ${alice}    ${bob}    ${closing}    ${carol}    ${stored}
