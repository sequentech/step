# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Voter options (VO-R1 and VO-R2 are release 10.1's; the rest are OVCS-only), observed in the real voting portal: how the browser
...              signs the ballot (voter_signing_policy), the ballot box's signed receipts
...              (receipts.policy), screen capture protection (screen_capture_policy), spoken
...              instructions (audio_instructions_policy), the voter's display settings
...              (voter_accessibility_settings_policy) and the paper-grid ballot
...              (contest candidates_layout). These are event options, so each value needs its own
...              event: four stories, each one event and one voter, together take every value;
...              VO-4 (with-credential) needs the stack's test credential issuer.
...              Each voter marks Alice, challenges that ballot and opens it outside the portal,
...              then marks Alice again and casts. Every story also gives Alice a plain description
...              and Bob an English one that takes precedence over his plain one.
...              See README.md, "OVCS voter options".
Resource         voter-review.resource
Library          VoterOptions
Test Timeout     15 minutes
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    family:portal-options    nightly    layer:portal-behaviour
...              scope:event.presentation    scope:contest.presentation    product:ovcs


*** Keywords ***
An event with one council contest whose voter options are
    [Arguments]    ${signing}    ${receipts}    ${capture}    ${audio}    ${accessibility}    ${layout}
    An event with one election and one council contest for Alice, Bob and Carol
    The council contest allows at most 1 selections
    The council contest allows unfilled positions without asking
    The election casts without a confirmation question
    The audit button is shown beside the cast button
    Candidates are listed alphabetically
    The event setting "presentation.voter_signing_policy" is ${signing}
    The event setting "presentation.receipts.policy" is ${receipts}
    The event setting "presentation.screen_capture_policy" is ${capture}
    The event setting "presentation.audio_instructions_policy" is ${audio}
    The event setting "presentation.voter_accessibility_settings_policy" is ${accessibility}
    The contest setting "presentation.candidates_layout" is ${layout}
    The candidate Alice setting "description" is Retired teacher
    The candidate Bob setting "description" is Not shown when an English one exists
    The candidate Bob setting "presentation.i18n.en.description" is Nurse
    The administrator imports the event, prepares it and opens online voting
    The published ballot style settings should be
    ...    election_event_presentation.voter_signing_policy=${signing}
    ...    election_event_presentation.receipts.policy=${receipts}
    ...    election_event_presentation.screen_capture_policy=${capture}
    ...    election_event_presentation.audio_instructions_policy=${audio}
    ...    election_event_presentation.voter_accessibility_settings_policy=${accessibility}
    ...    contests.0.presentation.candidates_layout=${layout}

An event with one council contest whose ballots are signed by the policy
    [Arguments]    ${signing}
    [Documentation]    Release 10.1's voter options: only the signing policy, since 10.1 has no
    ...                receipts, capture, audio, accessibility or layout policy. Alice has no English
    ...                description entry at all: release 10.1's translate (ui-core
    ...                services/translate.ts:9-23) returns an English entry even when it is null, so
    ...                a null one would hide her plain description where OVCS falls back to it.
    An event with one election and one council contest for Alice, Bob and Carol
    The council contest allows at most 1 selections
    The council contest allows unfilled positions without asking
    The election casts without a confirmation question
    The audit button is shown beside the cast button
    Candidates are listed alphabetically
    The event setting "presentation.voter_signing_policy" is ${signing}
    The candidate Alice setting "description" is Retired teacher
    The fixture leaves out the candidate Alice setting "presentation.i18n.en.description"
    The candidate Bob setting "description" is Not shown when an English one exists
    The candidate Bob setting "presentation.i18n.en.description" is Nurse
    The administrator imports the event, prepares it and opens online voting
    The published ballot style settings should be
    ...    election_event_presentation.voter_signing_policy=${signing}

The voter challenges the ballot and it opens with the published key
    The voter challenges the ballot and downloads it
    The downloaded ballot should open correctly against the published election key
    Its plaintext should select only Alice, ranked first, with no blank, invalid or declined flag
    Its ballot ID should be the one the review screen displayed
    A copy with an altered opening should fail verification
    No ballot should be stored for the voter


*** Test Cases ***
VO-1 Unsigned ballots, no receipts, no capture protection, no audio, no display settings, a list
    [Documentation]    Every option at its "off" value: nothing extra on any screen, a ballot without
    ...                a voter signature, identified by its hash.
    Given an event with one council contest whose voter options are
    ...    no-signature    disabled    disabled    disabled    disabled    list
    When the voter signs in to the voting portal
    And the voter opens the election's start screen
    Then the start screen should tell the voter "Your ballot is secret": no
    And the start screen should offer no audio instructions
    And the header should offer accessibility settings: no
    When the voter starts voting
    Then the candidates should be drawn as a list
    And the candidates should be listed as    Alice    Bob    Carol
    And the candidate descriptions should be    Alice=Retired teacher    Bob=Nurse    Carol=
    And the ballot should carry the capture watermark: no
    And printing should be blocked: no
    And leaving the window should hide the ballot: no
    And a screenshot key should bring no reminder
    When the voter selects only Alice and continues to review
    Then the review should show only Alice
    And the review should show the ballot hash as the ballot ID
    When the voter challenges the ballot and it opens with the published key
    Then the challenged ballot should carry no voter signature
    And the download should hold no ballot box receipt
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the receipt should show a ballot ID
    And exactly one ballot should be stored: the fresh one on the receipt

VO-2 Browser-signed ballots with ballot-box receipts, a capture warning, recorded audio only, display settings, a paper grid
    [Documentation]    The ballot is signed in the browser and the ballot box signs a receipt whose
    ...                short ID is the one the voter sees. The capture warning is shown without
    ...                masking. Recorded audio is offered only when the event has a recording; this
    ...                event has none, and recorded never falls back to the browser's voice.
    Given an event with one council contest whose voter options are
    ...    with-signature    signed-by-ballot-box    warn    recorded    enabled    paper-grid
    When the voter signs in to the voting portal
    And the voter opens the election's start screen
    Then the start screen should tell the voter "Your ballot is secret": yes
    And the start screen should offer no audio instructions
    And the header should offer accessibility settings: yes
    And choosing the text size "Large" should set the page text size to large
    When the voter starts voting
    Then the candidates should be drawn as a paper grid numbered    1. Alice    2. Bob    3. Carol
    And the paper grid heading should read "Vote for no more than 1"
    And the ballot should carry the capture watermark: yes
    And printing should be blocked: no
    And leaving the window should hide the ballot: no
    And a screenshot key should remind the voter "Please don't take screenshots of your ballot."
    When the voter marks only Alice on the paper grid and continues to review
    Then the paper-grid review should show only Alice
    And the review should show the ballot box's short ID as the ballot ID
    When the voter challenges the ballot and it opens with the published key
    Then the challenged ballot should carry a voter signature and no credential
    And the download should hold the ballot box's receipt for the review's ballot ID
    When the voter starts again
    And the voter marks only Alice on the paper grid and continues to review
    Then the paper-grid review should show only Alice
    When the voter casts the ballot
    Then the dialog at cast should be none
    And the receipt should show a ballot ID
    And the receipt should show the ballot box's short ID
    And exactly one valid ballot should be stored in the election

VO-3 Browser-signed ballots, no receipts, masked capture, synthesized audio, display settings, a list
    [Documentation]    The ballot is masked while the window is not in use and printing is blocked;
    ...                the start screen's spoken instructions can be read as a transcript. Signed in
    ...                the browser, so it runs on every stack; credentials are VO-4.
    Given an event with one council contest whose voter options are
    ...    with-signature    disabled    warn-and-mask    recorded-or-synthesized    enabled    list
    When the voter signs in to the voting portal
    And the voter opens the election's start screen
    Then the start screen should tell the voter "Your ballot is secret": yes
    And the start screen audio instructions should read "This page explains how to vote. First you choose your options, then you review them, and then you cast your ballot. Use the Tab key to reach the button that starts voting and press Enter. If a declaration is shown, tick its checkbox with the Space bar first."
    And the header should offer accessibility settings: yes
    When the voter starts voting
    Then the candidates should be drawn as a list
    And the candidate descriptions should be    Alice=Retired teacher    Bob=Nurse    Carol=
    And the ballot should carry the capture watermark: yes
    And printing should be blocked: yes
    And leaving the window should hide the ballot: yes
    And a screenshot key should remind the voter "Please don't take screenshots of your ballot."
    When the voter selects only Alice and continues to review
    Then the review should show only Alice
    And the review should show the ballot hash as the ballot ID
    When the voter challenges the ballot and it opens with the published key
    Then the challenged ballot should carry a voter signature and no credential
    And the download should hold no ballot box receipt
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the receipt should show a ballot ID
    And exactly one ballot should be stored: the fresh one on the receipt

VO-4 Credential-signed ballots from the test issuer
    [Documentation]    The review signs the ballot with the key the browser keeps and adds the
    ...                platform's credential, which the portal checks against the published issuer
    ...                before cast is enabled. Needs the stack's test credential issuer
    ...                (STEP_E2E_CREDENTIAL_ISSUER=test).
    [Tags]    needs-credential-issuer
    Given an event with one council contest whose voter options are
    ...    with-credential    disabled    disabled    disabled    disabled    list
    When the voter signs in to the voting portal
    And the voter starts voting
    And the voter selects only Alice and continues to review
    Then the review should show only Alice
    And the review should show the ballot hash as the ballot ID
    When the voter challenges the ballot and it opens with the published key
    Then the challenged ballot should carry a voter signature and a credential
    And the challenged ballot's credential should come from the test issuer
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the receipt should show a ballot ID
    And exactly one ballot should be stored: the fresh one on the receipt

VO-R1 Release 10.1 unsigned ballots carry no voter signature, and the candidates show their descriptions
    [Documentation]    Release 10.1 signs a ballot in the browser only under with-signature
    ...                (voting-portal hooks/useEncryptBallotForReview.ts:39-65).
    [Tags]    -product:ovcs    product:release-10.1    scope:candidate    scope:candidate.presentation
    Given an event with one council contest whose ballots are signed by the policy    no-signature
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be drawn as a list
    And the candidates should be listed as    Alice    Bob    Carol
    And the candidate descriptions should be    Alice=Retired teacher    Bob=Nurse    Carol=
    When the voter selects only Alice and continues to review
    Then the review should show only Alice
    When the voter challenges the ballot and it opens with the published key
    Then the challenged ballot should carry no voter signature
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the receipt should show a ballot ID
    And exactly one ballot should be stored: the fresh one on the receipt

VO-R2 Release 10.1 browser-signed ballots carry a voter signature and no credential, and the candidates show their descriptions
    [Documentation]    The browser signs with an ephemeral key (useEncryptBallotForReview.ts:39-65)
    ...                and windmill checks the signature when the fresh ballot is cast
    ...                (services/insert_cast_vote.rs:668-678).
    [Tags]    -product:ovcs    product:release-10.1    scope:candidate    scope:candidate.presentation
    Given an event with one council contest whose ballots are signed by the policy    with-signature
    When the voter signs in to the voting portal
    And the voter starts voting
    Then the candidates should be drawn as a list
    And the candidate descriptions should be    Alice=Retired teacher    Bob=Nurse    Carol=
    When the voter selects only Alice and continues to review
    Then the review should show only Alice
    When the voter challenges the ballot and it opens with the published key
    Then the challenged ballot should carry a voter signature and no credential
    When the voter starts again and reviews Alice alone
    And the voter casts the ballot
    Then the dialog at cast should be none
    And the receipt should show a ballot ID
    And exactly one ballot should be stored: the fresh one on the receipt
