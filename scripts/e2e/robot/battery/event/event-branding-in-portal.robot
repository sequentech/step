# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Companion P8: the event's branding as the voter sees it in the voting portal.
...              On OVCS the portal reads the event presentation from the published ballot style
...              (voting-portal/src/components/PortalChrome.tsx:124-127,221-222): the header logo is
...              the event's logo address, or the platform logo when the published presentation has
...              none (PortalChrome.tsx:135-140; the published presentation always names logo_url,
...              null when unset), and the event style sheet is applied after sanitizing
...              (PortalChrome.tsx:223-231, ui-core/src/services/sanitizePresentationCss.ts). Every
...              case keeps the same voter choice: Alice alone, whose challenged ballot is decoded
...              with the product's sequent-core and must select her candidate ID. Branding must change
...              what the voter sees and never what the ballot records.
...
...              Release 10.1 also brands the browser tab and the platform: its portal applies the
...              event's page title and icon and the platform branding policy (ui-core
...              src/services/pageBranding.ts:15-90, voting-portal App.tsx:177,
...              components/EventBranding/EventBranding.tsx:28-29); those cases are tagged
...              product:release-10.1. Without the policy the 10.1 portal shows the platform's branding.
Resource         ../portal/voter-ballot.resource
Resource         ../portal/voter-review.resource
Library          EventBranding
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
    [Documentation]    Release 10.1 checks the same logo with the version beside it in the case below.
    [Tags]    nightly    product:ovcs
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is null
    When the ballot of the imported event is open for its voter
    Then the header logo should be the platform logo
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

Without an event logo the voting portal header shows the platform logo and version
    [Tags]    nightly    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is null
    And the event setting "presentation.platform_branding_policy" is "show"
    When the ballot of the imported event is open for its voter
    Then the header logo should be the platform logo
    And the application version should be shown by the event's styles
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

With platform branding hidden the voting portal header shows a blank logo and no version
    [Tags]    nightly    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.logo_url" is null
    And the event setting "presentation.platform_branding_policy" is "hide"
    When the ballot of the imported event is open for its voter
    Then the header logo should be the blank logo
    And the application version should be hidden by the event's styles
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The voting portal browser tab shows the event's page title
    [Tags]    nightly    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.page_title" is "Robot Council Vote 2026"
    When the ballot of the imported event is open for its voter
    Then the browser tab title should be "Robot Council Vote 2026"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The voting portal browser tab shows the event's icon
    [Tags]    nightly    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.favicon_url" is "https://example.invalid/robot/event-icon.png"
    When the ballot of the imported event is open for its voter
    Then the browser tab icon should be "https://example.invalid/robot/event-icon.png"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

Without an event icon the voting portal browser tab shows the platform icon
    [Tags]    nightly    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.favicon_url" is null
    And the event setting "presentation.platform_branding_policy" is "show"
    When the ballot of the imported event is open for its voter
    Then the browser tab icon should be "/favicon-96x96.png"
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

With platform branding hidden and no event icon the voting portal browser tab shows no icon
    [Tags]    nightly    product:release-10.1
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

Candidate information and language choices leave Alice’s vote unchanged
    [Tags]    pr    scope:candidate.presentation.urls    scope:presentation.language_conf    product:ovcs
    [Documentation]    An address titled URL offers information. A picture needs the image flag.
    ...    Bob has the same picture address without that flag and Carol has no addresses.
    ...    OVCS only for now: the language menu is read by its items' menuitemradio role and lang
    ...    attribute (ui-essentials LanguageMenu.tsx), which release 10.1's menu items lack.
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

Candidate information leaves Alice's vote unchanged on release 10.1
    [Documentation]    The links half of the case above. The portal offers the address titled URL as
    ...    a link and the first address flagged as an image as the picture (voting-portal
    ...    services/ElectionConfigService.ts:12-18, components/Answer/Answer.tsx:104-105, :290-295).
    ...    Bob has the same picture address without that flag and Carol has no addresses.
    [Tags]    pr    scope:candidate.presentation.urls    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the candidate Alice setting "presentation.urls" is [{"url":"https://example.invalid/alice","title":"URL","is_image":false},{"url":"portrait.png","title":"Portrait","is_image":true,"kind":"image"}]
    And the candidate Bob setting "presentation.urls" is [{"url":"portrait.png","title":"Portrait","is_image":false,"kind":"image"}]
    And the fixture leaves out the candidate Carol setting "presentation.urls"
    When the ballot of the imported event is open for its voter
    Then the information link and picture for Alice should be    https://example.invalid/alice    /public/portrait.png
    And the information link and picture for Bob should be    none    none
    And the information link and picture for Carol should be    none    none
    And the voter chooses Alice and the challenged ballot selects her by candidate ID

The ballot list shows the planned close in Dubai on the next day while voting stays open
    [Documentation]    A display-only close at 20:15 UTC falls at 00:15 the next day in Dubai.
    ...    No automatic close is scheduled. Both the event and the election use UTC. Time zones
    ...    and the planned close are OVCS settings.
    [Tags]    scope:election.presentation.planned_voting_close    product:ovcs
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

The release 10.1 language menu lists the event's two languages
    [Documentation]    The portal passes the published enabled_language_codes to the header (voting-portal
    ...    App.tsx:92, :114), whose menu names each language in its own language (ui-essentials
    ...    LanguageMenu.tsx:112-119; ui-core translations en.ts:6, fr.ts:8).
    [Tags]    pr    scope:presentation.language_conf    product:release-10.1
    Given an event whose voter chooses Alice alone
    And the event setting "presentation.language_conf" is {"enabled_language_codes":["en","fr"],"default_language_code":"en"}
    When the ballot of the imported event is open for its voter
    Then the language menu should list    English    Français
    And the voter chooses Alice and the challenged ballot selects her by candidate ID
