# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    An administrator edits a candidate's Data form and an area's form in the OVCS
...              admin portal (Candidate/CandidateDataForm.tsx, Area/FormContent.tsx), in a real browser: reaches it through the sidebar's event tree (the area
...              through the event's Areas tab), changes a value with the form's own control, saves,
...              leaves the form and opens it again, and sees the value. The candidate values are then published;
...              the OVCS ballot style does not carry the area description, so that case ends with
...              the stored area.
Resource         admin-forms.resource
Test Teardown    Close the admin session and remove the event
Suite Teardown   The sign-in code step is back to its normal mode
Test Timeout     10 minutes
Test Tags        lane-browser    layer:admin-authoring

*** Test Cases ***
The administrator sets a candidate's type in the candidate form
    [Tags]    pr    scope:candidate
    Given the election event is imported with candidate Alice setting "type" as "robot-old-type"
    When the administrator opens the data form of candidate Alice
    And the administrator writes "robot-admin-type" in "type"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-admin-type" for "type"
    And the stored candidate Alice setting "type" should be "robot-admin-type"
    And a screenshot of the edited field named candidate-type-saved is saved
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.candidates[Alice].candidate_type" should be "robot-admin-type"

The candidate form shows the picture of the candidate's image document
    [Documentation]    Release 10.1's candidate form draws the picture of the document named by
    ...                image_document_id (admin-portal resources/Candidate/CandidateDataForm.tsx:115-118,
    ...                :369-373, :493-499), at tenant-<tenant>/document-<id>/<name> (hooks/useGetDocumentUrl.ts).
    ...                The import gives the document a new id, so the picture is matched against
    ...                the id the stored candidate holds.
    [Tags]    nightly    scope:candidate    product:release-10.1
    Given the election event is imported with candidate Alice setting "image_document_id" as "6f1f5b0e-0000-4000-8000-0000000000a1"
    When the administrator opens the data form of candidate Alice
    And the administrator opens the "Image" section
    Then the form should show the picture of the stored image document of candidate Alice

The administrator marks a candidate as a category list in the candidate form
    [Tags]    nightly    scope:candidate.presentation
    Given the election event is imported with candidate Alice setting "presentation.is_category_list" as false
    When the administrator opens the data form of candidate Alice
    And the administrator turns "presentation.is_category_list" on
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.is_category_list" should be on
    And the stored candidate Alice setting "presentation.is_category_list" should be true
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.candidates[Alice].presentation.is_category_list" should be true

The administrator marks a candidate as not a category list in the candidate form
    [Tags]    nightly    scope:candidate.presentation
    Given the election event is imported with candidate Alice setting "presentation.is_category_list" as true
    When the administrator opens the data form of candidate Alice
    And the administrator turns "presentation.is_category_list" off
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the switch "presentation.is_category_list" should be off
    And the stored candidate Alice setting "presentation.is_category_list" should be false
    When the administrator publishes the ballot
    Then the published ballot style setting "contests.0.candidates[Alice].presentation.is_category_list" should be false

The administrator describes an area in the area form
    [Tags]    nightly    scope:area
    Given the election event is imported with area setting "description" as "Robot old area description"
    When the administrator opens the area form from the event's areas
    And the administrator writes "Robot admin area description" in "description"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "Robot admin area description" for "description"
    And the stored area setting "description" should be "Robot admin area description"

The administrator marks a candidate as a disabled explicit invalid write-in option in one save
    [Documentation]    Each setting is changed with the control the candidate form binds to it
    ...                (Candidate/CandidateDataForm.tsx:347-350, :440-466) and saved once.
    [Tags]    nightly    scope:candidate.presentation
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    candidate:Alice.presentation.is_disabled=false
    ...    candidate:Alice.presentation.is_explicit_invalid=false
    ...    candidate:Alice.presentation.is_explicit_blank=false
    ...    candidate:Alice.presentation.is_write_in=false
    ...    candidate:Alice.presentation.invalid_vote_position=bottom
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the data form of candidate Alice
    And the administrator sets in the form    presentation.is_disabled=true
    ...    presentation.is_explicit_invalid=true
    ...    presentation.is_explicit_blank=true
    ...    presentation.is_write_in=true
    ...    presentation.invalid_vote_position=top
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.is_disabled=true
    ...    presentation.is_explicit_invalid=true
    ...    presentation.is_explicit_blank=true
    ...    presentation.is_write_in=true
    ...    presentation.invalid_vote_position=top
    And the stored candidate Alice settings should be    presentation.is_disabled=true
    ...    presentation.is_explicit_invalid=true
    ...    presentation.is_explicit_blank=true
    ...    presentation.is_write_in=true
    ...    presentation.invalid_vote_position="top"

The administrator makes a candidate an ordinary enabled option again in one save
    [Documentation]    The opposite values of the previous case, from those values.
    [Tags]    nightly    scope:candidate.presentation
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    candidate:Alice.presentation.is_disabled=true
    ...    candidate:Alice.presentation.is_explicit_invalid=true
    ...    candidate:Alice.presentation.is_explicit_blank=true
    ...    candidate:Alice.presentation.is_write_in=true
    ...    contest.presentation.allow_writeins=true
    ...    candidate:Alice.presentation.invalid_vote_position=top
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the data form of candidate Alice
    And the administrator sets in the form    presentation.is_disabled=false
    ...    presentation.is_explicit_invalid=false
    ...    presentation.is_explicit_blank=false
    ...    presentation.is_write_in=false
    ...    presentation.invalid_vote_position=bottom
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show the settings    presentation.is_disabled=false
    ...    presentation.is_explicit_invalid=false
    ...    presentation.is_explicit_blank=false
    ...    presentation.is_write_in=false
    ...    presentation.invalid_vote_position=bottom
    And the stored candidate Alice settings should be    presentation.is_disabled=false
    ...    presentation.is_explicit_invalid=false
    ...    presentation.is_explicit_blank=false
    ...    presentation.is_write_in=false
    ...    presentation.invalid_vote_position="bottom"

The administrator writes the candidate's external id and subtype in the candidate form
    [Documentation]    Text fields of the candidate form (Candidate/CandidateDataForm.tsx:405-408, :439), saved once.
    [Tags]    nightly    scope:candidate
    Given a synthetic election event with 1 eligible voters
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the data form of candidate Alice
    And the administrator writes "robot-candidate-external-1" in "external_id"
    And the administrator writes "robot-subtype" in "presentation.subtype"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "robot-candidate-external-1" for "external_id"
    And the form should show "robot-subtype" for "presentation.subtype"
    And the stored candidate Alice setting "external_id" should be "robot-candidate-external-1"
    And the stored candidate Alice setting "presentation.subtype" should be "robot-subtype"

The administrator renames an area and sets its weight in the area form
    [Documentation]    Text and number fields of the area drawer (Area/FormContent.tsx:199, :241-249), saved once.
    ...                The weight is drawn when the event weights votes by area.
    [Tags]    nightly    scope:area
    Given a synthetic election event with 1 eligible voters
    And apply fixture settings    event.presentation.weighted_voting_policy=areas-weighted-voting
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the area form from the event's areas
    And the administrator writes "Robot admin area" in "name"
    And the administrator writes "3" in "annotations.weight"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the form should show "Robot admin area" for "name"
    And the form should show "3" for "annotations.weight"
    And the stored area setting "name" should be "Robot admin area"
    And the stored area setting "annotations.weight" should be 3

The administrator places an area under another and links its contest in the area form
    [Documentation]    The parent is a reference AutocompleteInput (components/area/SelectArea.tsx:31-56,
    ...                Area/FormContent.tsx:220-224) and the contests a reference AutocompleteArrayInput
    ...                (:202-218); upsert_area stores the parent and the area-contest links (:80).
    [Tags]    nightly    scope:area    product:ovcs
    Given a synthetic election event with 1 eligible voters
    And the fixture adds the area "Robot second area"
    When the administrator imports the election event
    And the administrator signs in to the admin portal
    And the administrator opens the form of area "Robot second area" from the event's areas
    And the administrator picks "Council district" in the autocomplete "parent_id"
    And the administrator picks "Council seats" in the autocomplete "area_contest_ids"
    And the administrator saves the form
    And the administrator leaves the form and opens it again
    Then the autocomplete "parent_id" should show "Council district"
    And the autocomplete "area_contest_ids" should list Council seats
    And the stored area Robot second area should have the parent Council district
    And the stored area Robot second area should be linked to the contests Council seats
