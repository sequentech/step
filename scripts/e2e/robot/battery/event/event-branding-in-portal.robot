# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Companion P8: the event's branding as the voter sees it in the OVCS voting portal.
...              The portal reads the event presentation from the published ballot style
...              (voting-portal/src/components/PortalChrome.tsx:124-127,221-222): the header logo is
...              the event's logo address, or the platform logo when the published presentation has
...              none (PortalChrome.tsx:135-140; the published presentation always names logo_url,
...              null when unset), and the event style sheet is applied after sanitizing
...              (PortalChrome.tsx:223-231, ui-core/src/services/sanitizePresentationCss.ts). Every
...              case keeps the same voter choice: Alice alone, whose challenged ballot is decoded
...              with OVCS sequent-core and must select her candidate ID. Branding must change what
...              the voter sees and never what the ballot records.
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
    When the ballot of the imported event is open for its voter
    Then the header logo should be the address "https://example.invalid/robot/event-logo.png"
    And a screenshot of the header logo named branding-event-logo is saved
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

Without an event logo the voting portal header shows the platform logo
    [Tags]    nightly
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is null
    When the ballot of the imported event is open for its voter
    Then the header logo should be the platform logo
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

Candidate information and language choices leave Alice’s vote unchanged
    [Tags]    pr    scope:candidate.presentation.urls    scope:presentation.language_conf
    [Documentation]    An address titled URL offers information. A picture needs the image flag.
    ...    Bob has the same picture address without that flag and Carol has no addresses.
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.language_conf" is {"enabled_language_codes":["en","fr"],"default_language_code":"en"}
    And the candidate Alice setting "presentation.urls" is [{"url":"https://example.invalid/alice","title":"URL","is_image":false},{"url":"portrait.png","title":"Portrait","is_image":true,"kind":"image"}]
    And the candidate Bob setting "presentation.urls" is [{"url":"portrait.png","title":"Portrait","is_image":false,"kind":"image"}]
    And the fixture leaves out the candidate Carol setting "presentation.urls"
    When the ballot of the imported event is open for its voter
    Then the language menu should offer    en    fr
    And the information link and picture for Alice should be    https://example.invalid/alice    /public/portrait.png
    And the information link and picture for Bob should be    none    none
    And the information link and picture for Carol should be    none    none
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The ballot list shows the planned close in Dubai on the next day while voting stays open
    [Documentation]    A display-only close at 20:15 UTC falls at 00:15 the next day in Dubai.
    ...    No automatic close is scheduled. Both the event and the election use UTC.
    [Tags]    scope:election.presentation.planned_voting_close
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.voting_portal_datetime_format" is "iso-local"
    And the event setting "presentation.timezones" is {"primary":"UTC","configured":["UTC","Asia/Dubai"]}
    And the election setting "presentation.timezone" is "UTC"
    And the election setting "presentation.planned_voting_close" is {"scheduled_at":"2038-04-09T20:15:00Z","timezone":"Asia/Dubai"}
    And the event realm asks voters for a plain password
    And each contest's instruction follows its selection limit
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And a fresh browser session is opened for the voter
    And the voter signs in to the voting portal
    Then the election card should show the planned close "2038-04-10 00:15"
    And the stored online voting status of the election should be OPEN
