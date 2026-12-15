# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Candidate settings from import to the published ballot. The configured events in
...              configured-events.json are imported once and published; each case reads one setting
...              of Alice, Bob or Carol back from the stored candidate and, where the product carries
...              it, from the published ballot style. Import, storage and publication contracts only:
...              how blank, invalid and write-in options change a ballot is the ballot family's concern.
Library          ../common/BatteryElection.py
Library          EventContracts.py
Test Timeout     10 minutes
Test Tags        lane-stack    contract    layer:import-persistence-publication-contract

*** Test Cases ***
The published ballot lists each candidate in its imported contest
    [Tags]    scope:candidate    -contract    -layer:import-persistence-publication-contract    layer:service-behaviour
    Then in event A candidate Alice should belong to contest "Council seats"
    And in event A candidate Bob should belong to contest "Council seats"

The published ballot keeps the candidate's description
    [Tags]    scope:candidate
    Then in event A the stored candidate Alice setting "description" should be "Alice Example, synthetic candidate"
    And in event A the published ballot style setting "contests.0.candidates[Alice].description" should be "Alice Example, synthetic candidate"

The published ballot carries no candidate description when none is imported
    [Tags]    scope:candidate
    Then in event A the published ballot style setting "contests.0.candidates[Bob].description" should be null

The published ballot keeps the candidate's type
    [Tags]    scope:candidate
    Then in event A the stored candidate Alice setting "type" should be "robot-person"
    And in event A the published ballot style setting "contests.0.candidates[Alice].candidate_type" should be "robot-person"

The published ballot carries no candidate type when none is imported
    [Tags]    scope:candidate
    Then in event A the published ballot style setting "contests.0.candidates[Bob].candidate_type" should be null

The stored candidate keeps its external identifier
    [Tags]    scope:candidate
    Then in event A the stored candidate Alice setting "external_id" should be "robot-alice-a"

The stored candidate has no external identifier when none is imported
    [Tags]    scope:candidate
    Then in event A the stored candidate Bob has no "external_id" setting

The stored candidate keeps its image document reference as written
    [Tags]    scope:candidate
    Then in event A the stored candidate Alice setting "image_document_id" should be "robot-image-alice"

The stored candidate has no image document when none is imported
    [Tags]    scope:candidate
    Then in event A the stored candidate Bob has no "image_document_id" setting

The stored candidate keeps the public mark
    [Tags]    scope:candidate
    Then in event A the stored candidate Alice setting "is_public" should be true

The stored candidate keeps the private mark
    [Tags]    scope:candidate
    Then in event A the stored candidate Bob setting "is_public" should be false

The stored candidate has no visibility mark when none is imported
    [Tags]    scope:candidate
    Then in event A the stored candidate Carol has no "is_public" setting

The stored candidate keeps its labels
    [Tags]    scope:candidate
    Then in event A the stored candidate Alice setting "labels" should be {"robot-label": "alice"}

The stored candidate has no labels when none are imported
    [Tags]    scope:candidate
    Then in event A the stored candidate Bob has no "labels" setting

The published ballot keeps the candidate's telephone names
    [Documentation]    The annotation is stored and published unchanged in the data an IVR service would receive. Nothing reached or was used by a telephone system.
    [Tags]    scope:candidate    scope:candidate.annotations
    Then in event A the stored candidate Alice setting "annotations" should be {"ivr:i18n": "{\\"en\\":{\\"name\\":\\"Alice\\"}}"}
    And in event A the published ballot style setting "contests.0.candidates[Alice].annotations.ivr:i18n" should be "{\\"en\\":{\\"name\\":\\"Alice\\"}}"

The published ballot carries no candidate annotations when none are imported
    [Documentation]    The annotation is stored and published unchanged in the data an IVR service would receive. Nothing reached or was used by a telephone system.
    [Tags]    scope:candidate.annotations
    Then in event A the published ballot style setting "contests.0.candidates[Bob].annotations" should be null

The published ballot keeps the candidate's names in every language
    [Tags]    scope:candidate.presentation
    Then in event A the stored candidate Alice setting "presentation.i18n" should be {"en": {"name": "Alice", "description": "Synthetic candidate"}, "fr": {"name": "Alice FR"}}
    And in event A the published ballot style setting "contests.0.candidates[Alice].presentation.i18n" should be {"en": {"name": "Alice", "description": "Synthetic candidate"}, "fr": {"name": "Alice FR"}}
    And in event A the published ballot style setting "contests.0.candidates[Alice].name_i18n" should be {"en": "Alice", "fr": "Alice FR"}

The published ballot requests the invalid vote option at the top
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.invalid_vote_position" should be "top"

The published ballot requests the invalid vote option at the bottom
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.invalid_vote_position" should be "bottom"

The published ballot marks a candidate as a category list
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.is_category_list" should be true

The published ballot marks a candidate as not a category list
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.is_category_list" should be false

The published ballot marks a candidate as disabled
    [Tags]    scope:candidate.presentation
    Then in event A the stored candidate Carol setting "presentation.is_disabled" should be true
    And in event A the published ballot style setting "contests.0.candidates[Carol].presentation.is_disabled" should be true

The published ballot marks a candidate as not disabled
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.is_disabled" should be false

The published ballot marks a candidate as the explicit blank option
    [Tags]    scope:candidate.presentation
    Then in event H the published ballot style setting "contests.0.candidates[Alice].presentation.is_explicit_blank" should be true

The published ballot marks a candidate as not the explicit blank option
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.is_explicit_blank" should be false

The published ballot marks a candidate as the explicit invalid option
    [Tags]    scope:candidate.presentation
    Then in event H the published ballot style setting "contests.0.candidates[Bob].presentation.is_explicit_invalid" should be true

The published ballot marks a candidate as not the explicit invalid option
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.is_explicit_invalid" should be false

The published ballot marks a candidate as a write-in
    [Tags]    scope:candidate.presentation
    Then in event H the published ballot style setting "contests.0.candidates[Carol].presentation.is_write_in" should be true

The published ballot marks a candidate as not a write-in
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.is_write_in" should be false

The published ballot keeps a candidate sort position of zero
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.sort_order" should be 0

The published ballot keeps a positive candidate sort position
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.sort_order" should be 2

The published ballot keeps a negative candidate sort position
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Carol].presentation.sort_order" should be -1

The published ballot carries no candidate sort position when none is imported
    [Tags]    scope:candidate.presentation
    Then in event H the published ballot style setting "contests.0.candidates[Alice].presentation.sort_order" should be null

The published ballot keeps the candidate's subtype
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.subtype" should be "robot-subtype"

The published ballot carries no candidate subtype when none is imported
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.subtype" should be null

The published ballot keeps the candidate's links
    [Tags]    scope:candidate.presentation    scope:candidate.presentation.urls
    Then in event A the stored candidate Alice setting "presentation.urls" should be [{"url": "https://example.invalid/robot/robot-image-alice/alice.png", "kind": "image", "title": "Alice portrait", "is_image": true}]
    And in event A the published ballot style setting "contests.0.candidates[Alice].presentation.urls" should be [{"url": "https://example.invalid/robot/robot-image-alice/alice.png", "kind": "image", "title": "Alice portrait", "is_image": true}]

The published ballot carries no candidate links when none are imported
    [Tags]    scope:candidate.presentation
    Then in event A the published ballot style setting "contests.0.candidates[Carol].presentation.urls" should be null

The published ballot keeps a candidate link address
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.urls.0.url" should be "https://example.invalid/robot/bob"

The published ballot keeps a candidate link kind
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.urls.0.kind" should be "image"

The published ballot carries no link kind when none is imported
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.urls.0.kind" should be null

The published ballot keeps a candidate link title
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.urls.0.title" should be "Alice portrait"

The published ballot carries no link title when none is imported
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.urls.0.title" should be null

The published ballot marks a candidate link as an image
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Alice].presentation.urls.0.is_image" should be true

The published ballot marks a candidate link as not an image
    [Tags]    scope:candidate.presentation.urls
    Then in event A the published ballot style setting "contests.0.candidates[Bob].presentation.urls.0.is_image" should be false
