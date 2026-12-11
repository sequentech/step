# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Event settings the services act on. Each case imports its own synthetic event and
...              observes what the product does with the setting: whether the ballot can be published,
...              whether a voter may read the cast vote log, which language the voter sign-in uses,
...              whether an archived event takes ballots and who may import a labelled event. Every
...              refusal has a matched case that differs only in that one setting and is accepted.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Remove the local fixture and CLI session
Test Timeout     15 minutes
Test Tags        lane-stack    service-behaviour    layer:service-behaviour

*** Test Cases ***
A locked-down event cannot publish its ballot
    [Documentation]    The refusal is plain text (harvest/src/routes/ballot_publication.rs:155-160),
    ...                which does not keep its wording through Hasura, so the case checks the refusal
    ...                and that the product created no publication.
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.locked_down" is "locked-down"
    When the administrator imports the election event
    Then the stored event setting "presentation.locked_down" should be "locked-down"
    When the administrator tries to publish the ballot
    Then the publication should be refused
    And no ballot publication should exist for the event

An event that is not locked down publishes its ballot
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.locked_down" is "not-locked-down"
    When the administrator imports the election event
    And the administrator tries to publish the ballot
    Then the publication should be accepted
    And the published ballot style setting "election_event_presentation.locked_down" should be "not-locked-down"

The service gives a voter the cast vote log when the policy shows its tab
    [Tags]    scope:event.presentation
    [Documentation]    Configured event A (configured-events.json) shows the log tab.
    When in event A voter 1 asks for the cast vote log of the election
    Then the request should be accepted

The service refuses a voter the cast vote log when the policy hides its tab
    [Tags]    scope:event.presentation
    [Documentation]    Configured event B (configured-events.json) hides the log tab.
    When in event B voter 1 asks for the cast vote log of the election
    Then the request should be refused
    And the refusal should mention "show_cast_vote_logs policy is enabled"

Forcing the default language sets the voter realm's default and forced language
    [Tags]    scope:presentation.language_conf    scope:event.presentation
    [Documentation]    Configured event A offers English and French and forces French, the default.
    Then in event A the voter sign-in realm should default to the language "fr"
    And in event A the voter sign-in realm should force the language "fr"

Detecting the browser language leaves the voter realm without a forced language
    [Tags]    scope:presentation.language_conf    scope:event.presentation
    [Documentation]    Configured event B detects the browser language.
    Then in event B the voter sign-in realm should not force a language

An archived event takes no ballots and keeps its voting status
    [Documentation]    The event is prepared and opened first: the ceremony board batch leaves archived
    ...                events out (windmill/src/postgres/election_event.rs:662). It is then archived
    ...                with the admin portal's Archive action (admin-portal
    ...                src/components/menu/items/election-events/MenuActions.tsx:150-157). The cast path
    ...                refuses it (windmill/src/services/insert_cast_vote.rs:1120-1124) and a voting
    ...                status request is skipped (windmill/src/services/election_event_status.rs:160-163).
    [Tags]    scope:event
    Given a synthetic election event with 1 eligible voters
    And the event setting "is_archived" is false
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And the administrator archives the election event
    Then the stored event setting "is_archived" should be true
    When voter 1 tries to cast a ballot for Alice
    Then the ballot should be refused with "CheckStatusFailed"
    And the refusal message should be exactly "Election event is archived"
    And the ballot box of the election should hold 0 ballots
    When the administrator asks to close online voting for the whole event
    Then the stored online voting status of the election should be OPEN

An event that is not archived takes a ballot and closes on request
    [Tags]    scope:event
    Given a synthetic election event with 1 eligible voters
    And the event setting "is_archived" is false
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    Then the ballot box of the election should hold 1 ballot
    When the administrator asks to close online voting for the whole event
    Then the stored online voting status of the election should be CLOSED

An administrator without the event's permission label cannot import it
    [Tags]    scope:event    expected-refusal    -layer:service-behaviour    layer:expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the event setting "permission_label" is "robot-label-held-by-nobody"
    When importing the election event should be refused
    Then the failed import should report "The election event's permission label is outside the user's permission labels"
    And no election event from this case should be stored

The stored event has no permission label when none is imported
    [Tags]    scope:event    -layer:service-behaviour    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the event setting "permission_label"
    When the administrator imports the election event
    Then the stored event has no "permission_label" setting

The stored event has no permission label when an empty one is imported
    [Tags]    scope:event    -layer:service-behaviour    layer:import-persistence-publication-contract
    Given a synthetic election event with 1 eligible voters
    And the event setting "permission_label" is ""
    When the administrator imports the election event
    Then the stored event has no "permission_label" setting
