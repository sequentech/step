# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The administrator configures the event's results website with
...              `step-cli step configure-results-website`, which calls windmill's
...              configure_results_website_policy (windmill services/results_publication.rs:91-123).
...              It stores the policy as text in the event presentation, re-serializing the typed
...              presentation, so every other declared event setting is kept. Public results must
...              cover the whole event (windmill types/results_publication.rs:124-135).
...              A separate request to refresh the public index checks whether the service
...              honours the saved policy. The publication family tests results after a tally.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     5 minutes
Test Tags        lane-stack    scope:event.presentation.results_website    admin-authoring    layer:admin-authoring

*** Test Cases ***
The stored event keeps an enabled, public results website for the whole event
    [Tags]    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.elections_order" is "custom"
    When the administrator imports the election event
    And the administrator configures the results website as enabled, public, full_event
    Then refreshing the public results index should report the website is enabled
    Then the stored event setting "presentation.results_website" should be "{\\"status\\":\\"enabled\\",\\"access\\":\\"public\\",\\"visibility_scope\\":\\"full_event\\"}"
    And the stored event setting "presentation.elections_order" should be "custom"

The stored event keeps a disabled results website for signed-in voters by area
    [Tags]    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.elections_order" is "custom"
    When the administrator imports the election event
    And the administrator configures the results website as disabled, authenticated, area_based
    Then refreshing the public results index should report the website is disabled
    Then the stored event setting "presentation.results_website.status" should be "disabled"
    And the stored event setting "presentation.results_website.access" should be "authenticated"
    And the stored event setting "presentation.results_website.visibility_scope" should be "area_based"
    And the stored event setting "presentation.elections_order" should be "custom"

A public results website limited to areas is refused
    [Documentation]    The matched accepted case above stores the same area scope for signed-in voters.
    [Tags]    expected-refusal    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    And the administrator tries to configure the results website as enabled, public, area_based
    Then the configuration should be refused because "Public results must use full_event visibility"

A results website for signed-in voters may be limited to areas
    [Documentation]    The accepted counterpart of the refusal above: the same area scope with
    ...                authenticated instead of public access (windmill types/results_publication.rs:124-135).
    [Tags]    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    And the administrator tries to configure the results website as enabled, authenticated, area_based
    Then the configuration should be accepted
    And the stored event setting "presentation.results_website.access" should be "authenticated"

A public results website may cover the whole event
    [Documentation]    The accepted counterpart of the refusal above: the same public access with the
    ...                whole event instead of areas (windmill types/results_publication.rs:124-135).
    [Tags]    service-behaviour    -admin-authoring    -layer:admin-authoring    layer:service-behaviour
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    And the administrator tries to configure the results website as enabled, public, full_event
    Then the configuration should be accepted
    And the stored event setting "presentation.results_website.visibility_scope" should be "full_event"
