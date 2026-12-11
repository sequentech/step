# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The administrator configures the event's results website with
...              `step-cli step configure-results-website`, the release's own writer. The product
...              stores the policy as text in the event presentation and keeps every other event
...              setting. Admin authoring and storage contract; publishing results to the website
...              after a tally belongs to the access and publication family.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     5 minutes
Test Tags        lane-stack    scope:event.presentation.results_website    admin-authoring    layer:admin-authoring

*** Test Cases ***
The stored event keeps an enabled, public results website for the whole event
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.elections_order" is "custom"
    When the administrator imports the election event
    And the administrator configures the results website as enabled, public, full_event
    Then the stored event setting "presentation.results_website" should be "{\\"status\\":\\"enabled\\",\\"access\\":\\"public\\",\\"visibility_scope\\":\\"full_event\\"}"
    And the stored event setting "presentation.elections_order" should be "custom"

The stored event keeps a disabled results website for signed-in voters by area
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.elections_order" is "custom"
    When the administrator imports the election event
    And the administrator configures the results website as disabled, authenticated, area_based
    Then the stored event setting "presentation.results_website.status" should be "disabled"
    And the stored event setting "presentation.results_website.access" should be "authenticated"
    And the stored event setting "presentation.results_website.visibility_scope" should be "area_based"
    And the stored event setting "presentation.elections_order" should be "custom"
