# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    OVCS-only event policies the services act on: ballot box seals, ballot-box receipts,
...              voter credentials, the electoral log signer, the ballot identity and the voter file
...              digest. Each case imports its own synthetic event and observes what the product does;
...              every refusal has a matched case that differs in that one setting and is accepted.
...              The stack is the battery's: it has no voter credential HSM and no external electoral
...              log signer (VOTER_CREDENTIAL_HSM_URL is empty in .devcontainer/docker-compose-base.yml),
...              so the cases that need one observe the refusal OVCS gives without it.
...              Release 10.1 has none of these policies (no seals, receipts, credentials or
...              ballot identity), so the whole suite is tagged product:ovcs.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     15 minutes
Test Tags        lane-stack    service-behaviour    layer:service-behaviour    product:ovcs

*** Test Cases ***
Closing voting seals each ballot box and keeps the seal record restricted
    [Documentation]    seal-at-close: the close creates one seal per ballot box in its own transaction
    ...                (windmill services/ballot_box_seal/mod.rs on_close); windmill then seals and
    ...                publishes it (tasks/seal_ballot_boxes.rs). A restricted record has no public path
    ...                (services/ballot_box_seal/publish.rs record_public_path).
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is "seal-at-close"
    And the event setting "presentation.ballot_box_seal_record_policy" is "restricted"
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And the administrator sets online voting to CLOSED
    Then the stored online voting status of the election should be CLOSED
    And the election should have 1 ballot box seals
    And every ballot box seal of the election should be published without a public record

A public seal record gets a public path
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is "seal-at-close"
    And the event setting "presentation.ballot_box_seal_record_policy" is "public"
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And the administrator sets online voting to CLOSED
    Then the stored online voting status of the election should be CLOSED
    And the election should have 1 ballot box seals
    And every ballot box seal of the election should be published with a public record

Closing voting seals nothing when the event does not seal
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_box_seal_policy" is "do-not-seal"
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And voter 1 casts a ballot for Alice
    And the administrator sets online voting to CLOSED
    Then the stored online voting status of the election should be CLOSED
    And the election should have 0 ballot box seals

With ballot-box receipts the ballot box takes no ballot it has not received and signed
    [Documentation]    Publication adds the event's ballot box key to the ballot style
    ...                (windmill services/ballot_box_key.rs ballot_box_key_for_publication). The cast
    ...                path then refuses a ballot sent straight to the ballot box
    ...                (services/insert_cast_vote.rs:507-516, BallotCastSignatureRequired), which
    ...                harvest answers with PokValidationFailed (harvest routes/insert_cast_vote.rs:320-330).
    [Tags]    scope:event.presentation.receipts    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.receipts" is {"policy": "signed-by-ballot-box", "checks_period_policy": "unlimited"}
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    Then the published ballot style should carry a "ballot_box_key" setting
    When voter 1 tries to cast a ballot for Alice
    Then the ballot should be refused with "PokValidationFailed"
    And the ballot box of the election should hold 0 ballots

Without ballot-box receipts the ballot box takes the ballot as sent
    [Tags]    scope:event.presentation.receipts    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.receipts" is {"policy": "disabled", "checks_period_policy": "unlimited"}
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    Then the published ballot style carries no "ballot_box_key" setting
    When voter 1 tries to cast a ballot for Alice
    Then the ballot should be accepted
    And the ballot box of the election should hold 1 ballot

Without a credential HSM, requiring voter credentials stops the publication
    [Documentation]    windmill services/voter_credentials.rs issuer_for_publication: an event whose
    ...                voter signing policy requires credentials publishes the HSM's issuer key, and
    ...                is refused where the platform has no credential HSM. The matched case with
    ...                voter signatures but no credentials publishes.
    [Tags]    scope:event.presentation    expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.voter_signing_policy" is "with-credential"
    When the administrator imports the election event
    Then the stored event setting "presentation.voter_signing_policy" should be "with-credential"
    When the administrator tries to publish the ballot
    Then the publication should fail because "requires voter credentials, which this installation can't issue: it has no HSM service"

Voter signatures without credentials publish a ballot with no credential issuer
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.voter_signing_policy" is "with-signature"
    When the administrator imports the election event
    And the administrator tries to publish the ballot
    Then the publication should be accepted
    And the published ballot style carries no "voter_credential_issuer" setting

An event whose log an external signer signs is refused on an installation without one
    [Documentation]    windmill services/electoral_log_board.rs: the board key of an external-signer event
    ...                comes from the installed external signers (services/electoral_log_signers.rs
    ...                installed), which the battery's stack does not have. The software signer is the
    ...                matched accepted case below.
    [Tags]    scope:event.presentation    expected-refusal
    [Teardown]    Remove the local fixture and CLI session
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.electoral_log_signer_policy" is "external"
    When importing the election event should be refused
    Then the import refusal should report "signed by an external signer, and this installation has none: refused"
    And no election event from this case should be stored

An event whose log the software signer signs imports and publishes
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.electoral_log_signer_policy" is "software"
    When the administrator imports the election event
    And the administrator tries to publish the ballot
    Then the publication should be accepted
    And the published ballot style setting "election_event_presentation.electoral_log_signer_policy" should be "software"

A pseudonymous event with signed receipts and voter signatures imports
    [Documentation]    The accepted counterpart of the pseudonym refusals in
    ...                settings-refused-at-import.robot (sequent-core election_config/validate.rs
    ...                check_ballot_identity).
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_identity" is "pseudonym"
    And the event setting "presentation.voter_signing_policy" is "with-signature"
    And the event setting "presentation.receipts" is {"policy": "signed-by-ballot-box", "checks_period_policy": "unlimited"}
    When the administrator imports the election event
    Then the stored event setting "presentation.ballot_identity" should be "pseudonym"

A voter file without its digest is refused when the event requires one
    [Documentation]    windmill tasks/import_users.rs:262-273: under REQUIRED_SHA256 the voter import
    ...                task refuses a file without a declared SHA-256 (sequent-core
    ...                types/voter_import.rs validate_declared_sha256).
    [Tags]    scope:event.presentation    expected-refusal
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.file_integrity_policy" is "REQUIRED_SHA256"
    When the administrator imports the election event without its census
    And the administrator imports the census without a SHA-256
    Then the census import should be refused
    And a failed task of the event should report "A certified file SHA-256 is required"
    And the event's voter realm should hold 0 of this case's voters

A voter file with its digest is accepted when the event requires one
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.file_integrity_policy" is "REQUIRED_SHA256"
    When the administrator imports the election event without its census
    And the administrator imports the census with its SHA-256
    Then the census import should be accepted
    And the event's voter realm should hold 1 of this case's voters

A voter file without its digest is accepted when the digest is optional
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.file_integrity_policy" is "OPTIONAL"
    When the administrator imports the election event without its census
    And the administrator imports the census without a SHA-256
    Then the census import should be accepted
    And the event's voter realm should hold 1 of this case's voters

A voter-id event imports without signed receipts or voter signatures
    [Documentation]    The pseudonym refusals in settings-refused-at-import.robot apply only to a
    ...                pseudonymous event (sequent-core election_config/validate.rs:369-371): the same
    ...                disabled receipts and unsigned ballots are accepted with voter-id identity.
    [Tags]    scope:event.presentation
    Given a synthetic election event with 1 eligible voters
    And the event setting "presentation.ballot_identity" is "voter-id"
    And the event setting "presentation.voter_signing_policy" is "no-signature"
    And the event setting "presentation.receipts" is {"policy": "disabled"}
    When the administrator imports the election event
    Then the stored event setting "presentation.ballot_identity" should be "voter-id"
