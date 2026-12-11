# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Companion P8: the event's branding as the voter sees it in the release voting
...              portal. The portal reads the branding from the published ballot style
...              (voting-portal/src/App.tsx:87-89): the header logo (App.tsx:116,
...              ui-core/src/services/pageBranding.ts:25-32), the browser tab title and icon
...              (pageBranding.ts:56-90, App.tsx:177), the platform branding policy
...              (pageBranding.ts:15-16, components/EventBranding/EventBranding.tsx:28-29) and the
...              event style sheet (EventBranding.tsx:45-49). Every case keeps the same voter
...              choice: Alice alone, whose challenged ballot is decoded with release sequent-core
...              and must select her candidate ID. Branding must change what the voter sees and
...              never what the ballot records.
Resource         ../portal/voter-ballot.resource
Resource         ../portal/voter-review.resource
Library          EventBranding.py
Test Teardown    Close the voter ballot
Test Timeout     10 minutes
Test Tags        lane-browser    layer:portal-behaviour    scope:event.presentation

*** Keywords ***
An event whose voter chooses Alice alone
    A synthetic election event with 1 eligible voters
    The contest setting "min_votes" is 0
    The contest setting "max_votes" is 1
    The contest setting "presentation.under_vote_policy" is "allowed"
    The election setting "presentation.audit_button_cfg" is "show"

The voter chooses Alice and the challenged ballot selects her by candidate ID
    When the voter selects only Alice and continues to review
    Then the review should show only Alice
    And the voter challenges one ballot for Alice and it opens correctly

*** Test Cases ***
The voting portal header shows the event's own logo
    [Tags]    pr
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is "https://example.invalid/robot/event-logo.png"
    And the event setting "presentation.platform_branding_policy" is "show"
    When the ballot of the imported event is open for its voter
    Then the header logo should be the address "https://example.invalid/robot/event-logo.png"
    And a screenshot of the header logo named branding-event-logo is saved
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

Without an event logo the voting portal header shows the platform logo and version
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is null
    And the event setting "presentation.platform_branding_policy" is "show"
    When the ballot of the imported event is open for its voter
    Then the header logo should be the platform logo
    And the application version should be shown by the event's styles
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

With platform branding hidden the voting portal header shows a blank logo and no version
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is null
    And the event setting "presentation.platform_branding_policy" is "hide"
    When the ballot of the imported event is open for its voter
    Then the header logo should be the blank logo
    And the application version should be hidden by the event's styles
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The voting portal browser tab shows the event's page title
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.page_title" is "Robot Council Vote 2026"
    When the ballot of the imported event is open for its voter
    Then the browser tab title should be "Robot Council Vote 2026"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The voting portal browser tab shows the event's icon
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.favicon_url" is "https://example.invalid/robot/event-icon.png"
    When the ballot of the imported event is open for its voter
    Then the browser tab icon should be "https://example.invalid/robot/event-icon.png"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

Without an event icon the voting portal browser tab shows the platform icon
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.favicon_url" is null
    And the event setting "presentation.platform_branding_policy" is "show"
    When the ballot of the imported event is open for its voter
    Then the browser tab icon should be "/favicon-96x96.png"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

With platform branding hidden and no event icon the voting portal browser tab shows no icon
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.favicon_url" is null
    And the event setting "presentation.platform_branding_policy" is "hide"
    When the ballot of the imported event is open for its voter
    Then the browser tab icon should be "data:,"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The event's style sheet changes how the voting portal shows candidate names
    [Tags]    pr
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.css" is ".candidate-title { letter-spacing: 7px; }"
    When the ballot of the imported event is open for its voter
    Then the letter spacing of candidate Alice should be "7px"
    And a screenshot of candidate Alice's title named branding-event-css is saved
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

Without a style sheet the voting portal shows candidate names with the portal's default spacing
    [Tags]    nightly
    [Documentation]    The candidate title is an MUI Typography in the body1 variant at 16px
    ...    (ui-essentials/src/components/Candidate/Candidate.tsx:229-233), and the portal theme leaves
    ...    body1's letter spacing at MUI 7.3.2's default: 0.15 over a 16 font size, rounded to 0.00938em
    ...    (@mui/material/styles/createTypography.js:58,72). At 16px that is 0.15008px.
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.css" is ""
    When the ballot of the imported event is open for its voter
    Then the letter spacing of candidate Alice should not be "7px"
    And the letter spacing of candidate Alice should be "0.15008px"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID
