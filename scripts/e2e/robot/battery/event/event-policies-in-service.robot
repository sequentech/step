# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Event settings the services act on. Each case imports its own synthetic event and
...              observes what the product does with the setting: whether the ballot can be published,
...              whether a voter may read the cast vote log, which language the voter sign-in uses,
...              whether an archived event takes ballots and who may import a labelled event. Every
...              refusal has a matched case that differs only in that one setting and is accepted.
Library          BatteryElection
Library          EventContracts
Test Teardown    Remove the local fixture and CLI session
Test Timeout     15 minutes
Test Tags        lane-stack    service-behaviour    layer:service-behaviour

*** Test Cases ***
A locked-down event cannot publish its ballot
    [Documentation]    harvest refuses with 403 "Election event is locked down"
    ...                (harvest/src/routes/ballot_publication.rs:169-180; :133-144 on release 10.1) and
    ...                step-cli reports that wording; the case checks it and that the product created no
    ...                publication.
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.locked_down" is "locked-down"
    When the administrator imports the election event
    Then the stored event setting "presentation.locked_down" should be "locked-down"
    When the administrator tries to publish the ballot
    Then the publication should be refused
    And the refusal should mention "Election event is locked down"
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
    ...                src/components/menu/items/election-events/MenuActions.tsx:230-240). The cast path
    ...                refuses it (windmill/src/services/insert_cast_vote.rs:1553-1557) and a voting
    ...                status request is skipped (windmill/src/services/election_event_status.rs:102-104).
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

Anyone can locate a cast ballot by its Ballot ID when the event enables the public lookup
    [Documentation]    Release 10.1's harvest answers POST /api/public/locate-ballot without credentials
    ...                (harvest/src/routes/public_ballot_lookup.rs public_locate_ballot): found only
    ...                when the ballot is in the election's ballot box and the stored event presentation
    ...                says enabled, read in the lookup's own query (windmill/src/postgres/cast_vote.rs
    ...                is_ballot_publicly_recorded). An unknown Ballot ID is not found. The matched
    ...                disabled case below finds nothing.
    [Tags]    scope:event.presentation    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.public_ballot_lookup_policy" is "enabled"
    When the administrator imports the election event
    Then the stored event setting "presentation.public_ballot_lookup_policy" should be "enabled"
    When the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    Then the public ballot lookup of voter 1's Ballot ID should answer found
    And the public ballot lookup of an unknown Ballot ID should answer not-found

A cast ballot is not found by the public lookup when the event disables it
    [Tags]    scope:event.presentation    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.public_ballot_lookup_policy" is "disabled"
    When the administrator imports the election event
    Then the stored event setting "presentation.public_ballot_lookup_policy" should be "disabled"
    When the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    Then the ballot box of the election should hold 1 ballot
    And the public ballot lookup of voter 1's Ballot ID should answer not-found

An event that publishes only after lockdown still publishes before it is locked down
    [Documentation]    Ignored-path case: the product declares publish_policy (sequent-core src/ballot.rs:1366
    ...                on OVCS) but no service decides on it; publication is gated by locked_down alone
    ...                (harvest/src/routes/ballot_publication.rs:169-180; :155-160 on release 10.1, where no
    ...                harvest or windmill code reads publish_policy either). Storage contract, not behaviour.
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.publish_policy" is "after-lockdown"
    And the event setting "presentation.locked_down" is "not-locked-down"
    When the administrator imports the election event
    And the administrator tries to publish the ballot
    Then the publication should be accepted
    And the published ballot style setting "election_event_presentation.publish_policy" should be "after-lockdown"

A candidate picture is accepted when its address names the same document
    [Documentation]    Keep the address from the mismatched picture refusal. Only the document ID changes.
    ...                OVCS checks that a picture address names its document (sequent-core
    ...                election_config/validate.rs check_images); release 10.1 has no such check.
    [Tags]    scope:candidate    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And the candidate Alice setting "image_document_id" is "robot-image-other"
    And the candidate Alice setting "presentation.urls" is [{"url": "https://example.invalid/robot/robot-image-other/alice.png", "kind": "image", "title": "Alice portrait", "is_image": true}]
    When the administrator imports the election event
    Then the stored candidate Alice setting "image_document_id" should be "robot-image-other"

An administrator missing the election permission label cannot start the event's key ceremony
    [Documentation]    In the Keys tab case the same administrator succeeds with an unlabelled election.
    ...                OVCS only for now: release 10.1 answers an administrator without permission labels
    ...                with an error instead of the permission-labels refusal
    ...                (windmill services/ceremonies/keys_ceremony.rs validate_permission_labels).
    [Tags]    scope:election    expected-refusal    layer:expected-refusal    -layer:service-behaviour    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And the election setting "permission_label" is "harbour"
    When the administrator imports the election event
    Then the administrator without the election label should be refused a key ceremony

An administrator without the event's permission label cannot import it
    [Documentation]    Release 10.1 refuses the import of an event whose permission label the
    ...                administrator does not hold (harvest src/routes/insert_election_event.rs:70).
    [Tags]    scope:event    expected-refusal    -layer:service-behaviour    layer:expected-refusal    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    And the event setting "permission_label" is "robot-label-held-by-nobody"
    When importing the election event should be refused
    Then the import refusal should report "The election event's permission label is outside the user's permission labels"
    And no election event from this case should be stored

An event reader sees a labelled event only while they hold its permission label
    [Documentation]    Release 10.1's Hasura admits an event row to the election-event-read role only
    ...                when its permission label is empty or one the reader holds
    ...                (hasura/metadata/databases/backend-db/tables/sequent_backend_election_event.yaml:287-297).
    ...                The administrator holds no label, so the same row disappears once it carries one.
    [Tags]    scope:event    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    Then an event reader should see the event
    When the stored event's permission label becomes "robot-label-held-by-nobody"
    Then an event reader should not see the event

The stored event has no permission label when none is imported
    [Tags]    scope:event    -layer:service-behaviour    layer:import-persistence-publication-contract    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    And the fixture leaves out the event setting "permission_label"
    When the administrator imports the election event
    Then the stored event has no "permission_label" setting

The stored event has no permission label when an empty one is imported
    [Tags]    scope:event    -layer:service-behaviour    layer:import-persistence-publication-contract    product:release-10.1
    Given a synthetic election event with 1 eligible voters
    And the event setting "permission_label" is ""
    When the administrator imports the election event
    Then the stored event has no "permission_label" setting
