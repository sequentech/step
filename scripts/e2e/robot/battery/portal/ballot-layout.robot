# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Presentation companions: what the release voting portal shows for ballot
...              presentation fields that other families only read back after import. Each case
...              has its own event and voter. The voter's choice stays fixed (Alice for Council
...              seats, and Dan where a second contest exists), so a case passes only when the
...              review lists exactly that choice and the challenged ballot, opened outside the
...              portal, selects exactly those stored candidate ids. Each pair of cases differs in
...              one field, and only the named screen element may differ between them.
Resource         voter-review.resource
Library          BallotLayout.py
Library          BallotBehaviour.py
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    companion    nightly    layer:portal-behaviour
Test Timeout     10 minutes


*** Test Cases ***
P1a Two contests with the same page name share the first voting page
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And a second contest "Board seats" for Dan, Eve
    And the contests are ordered Council seats, then Board seats
    And the contest Council seats setting "presentation.pagination_policy" is ballot
    And the contest Board seats setting "presentation.pagination_policy" is ballot
    When the voter's ballot is open
    And the voter selects Alice, Dan on each page until the review
    Then the voting pages should have shown Council seats, Board seats
    And the review should show only Alice, Dan
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P1b Two contests with different page names get a voting page each
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And a second contest "Board seats" for Dan, Eve
    And the contests are ordered Council seats, then Board seats
    And the contest Council seats setting "presentation.pagination_policy" is page-one
    And the contest Board seats setting "presentation.pagination_policy" is page-two
    When the voter's ballot is open
    And the voter selects Alice, Dan on each page until the review
    Then the voting pages should have shown Council seats then Board seats
    And the review should show only Alice, Dan
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P2a The explicit invalid option placed at the top is listed above the candidates
    [Tags]    scope:candidate.presentation
    Given a council election for Alice, Bob and Carol
    And the contest Council seats offers an explicit invalid option "Invalid vote"
    And the candidate Invalid vote setting "presentation.invalid_vote_position" is top
    When the voter's ballot is open
    Then the explicit invalid option should be listed at the top of the contest
    And the voter chooses Alice and challenges the ballot

P2b The explicit invalid option placed at the bottom is listed below the candidates
    [Tags]    scope:candidate.presentation
    Given a council election for Alice, Bob and Carol
    And the contest Council seats offers an explicit invalid option "Invalid vote"
    And the candidate Invalid vote setting "presentation.invalid_vote_position" is bottom
    When the voter's ballot is open
    Then the explicit invalid option should be listed at the bottom of the contest
    And the voter chooses Alice and challenges the ballot

P3a The start screen is titled with the election's name
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And the election setting "presentation.start_screen_title_policy" is election
    When the voter reaches the start screen
    Then the start screen title should read "City council"
    And the voter starts voting and chooses Alice and challenges the ballot

P3b The start screen is titled with the event's name
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And the event setting "presentation.i18n.en.name" is Spring council vote
    And the election setting "presentation.start_screen_title_policy" is election-event
    When the voter reaches the start screen
    Then the start screen title should read "Spring council vote"
    And the voter starts voting and chooses Alice and challenges the ballot

P4a A mandatory declaration holds Start Voting until it is ticked
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And the election setting "presentation.security_confirmation_policy" is mandatory
    When the voter reaches the start screen
    Then the start screen should ask for the declaration before voting
    And the voter starts voting and chooses Alice and challenges the ballot

P4b Without a declaration Start Voting is available at once
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And the election setting "presentation.security_confirmation_policy" is none
    When the voter reaches the start screen
    Then the start screen should let the voter start without a declaration
    And the voter starts voting and chooses Alice and challenges the ballot

P5a Back on the voting screen returns to the start screen
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And the election setting "presentation.voting_screen_back_policy" is start-screen
    When the voter's ballot is open
    And the voter goes back from the first voting page
    Then the voter should be on the start screen
    And the voter starts voting and chooses Alice and challenges the ballot

P5b Back on the voting screen returns to the election list
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And the election setting "presentation.voting_screen_back_policy" is election-selection-screen
    When the voter's ballot is open
    And the voter goes back from the first voting page
    Then the voter should be on the election list
    And the voter starts voting and chooses Alice and challenges the ballot

P6a Lists that cannot collapse show their candidates without a toggle
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on one candidate list
    And the contest setting "presentation.collapsible_lists" is disabled
    When the voter's ballot is open
    Then the candidate list toggle should be absent
    And Alice should be visible on the voting screen
    And the voter chooses Alice and challenges the ballot

P6b Collapsible lists that start expanded show their candidates
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on one candidate list
    And the contest setting "presentation.collapsible_lists" is enabled-expanded
    When the voter's ballot is open
    Then the candidate list toggle should be expanded
    And Alice should be visible on the voting screen
    And the voter chooses Alice and challenges the ballot

P6c Collapsible lists that start collapsed hide their candidates until expanded
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on one candidate list
    And the contest setting "presentation.collapsible_lists" is enabled-collapsed
    When the voter's ballot is open
    Then the candidate list toggle should be collapsed
    And Alice should be hidden on the voting screen
    When the voter expands the candidate lists
    Then Alice should be visible on the voting screen
    And the voter chooses Alice and challenges the ballot

P7a Lists and candidates both checkable: the list has a checkbox of its own
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on one candidate list
    And the contest setting "presentation.enable_checkable_lists" is allow-selecting-candidates-and-lists
    When the voter's ballot is open
    Then the candidate list should have a checkbox of its own
    And the voter chooses Alice and challenges the ballot

P7b Only candidates checkable: the list has no checkbox of its own
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on one candidate list
    And the contest setting "presentation.enable_checkable_lists" is allow-selecting-candidates
    When the voter's ballot is open
    Then the candidate list should not have a checkbox of its own
    And the voter chooses Alice and challenges the ballot

P9a Descriptions in English come from the election's and contest's English texts
    [Tags]    scope:election.presentation    scope:contest.presentation
    Given a council election with descriptions in English and French
    And the voter reads the portal in English
    When the voter reaches the start screen
    Then the start screen description should read "Choose the city council."
    When the voter starts voting
    Then the council contest description should read "Choose one councillor."
    And the voter chooses Alice and challenges the ballot

P9b Descriptions in French come from the election's and contest's French texts
    [Tags]    scope:election.presentation    scope:contest.presentation
    Given a council election with descriptions in English and French
    And the voter reads the portal in French
    When the voter reaches the start screen
    Then the start screen description should read "Choisissez le conseil municipal."
    When the voter starts voting
    Then the council contest description should read "Choisissez un conseiller."
    And the voter chooses Alice and challenges the ballot

P9c Without translated text the start screen shows the election's plain description
    [Tags]    scope:election
    Given a council election for Alice, Bob and Carol
    And the election setting "description" is The council meets monthly.
    And the election setting "presentation.i18n.en.description" is ${EMPTY}
    When the voter reaches the start screen
    Then the start screen description should read "The council meets monthly."
    And the voter starts voting and chooses Alice and challenges the ballot

P10a Candidate lists and subtypes are headed and ordered as the contest presents them
    [Tags]    scope:contest.presentation    scope:contest.presentation.types_presentation
    ...       scope:contest.presentation.types_presentation.subtypes_presentation
    Given a council election with Alice and Bob on the north list and Carol on the south list
    And the contest setting "presentation.types_presentation" is {"north": {"name_i18n": {"en": "North ward"}, "sort_order": 0, "subtypes_presentation": {"incumbent": {"name_i18n": {"en": "Incumbents"}, "sort_order": 0}}}, "south": {"name_i18n": {"en": "South ward"}, "sort_order": 1}}
    When the voter's ballot is open
    Then the candidate list headings should read    North ward    South ward
    And the subtype headings should read    Incumbents
    And the voter chooses Alice and challenges the ballot

P10b Reversing the lists' sort order reverses their headings and nothing else
    [Tags]    scope:contest.presentation    scope:contest.presentation.types_presentation
    ...       scope:contest.presentation.types_presentation.subtypes_presentation
    Given a council election with Alice and Bob on the north list and Carol on the south list
    And the contest setting "presentation.types_presentation" is {"north": {"name_i18n": {"en": "North ward"}, "sort_order": 1, "subtypes_presentation": {"incumbent": {"name_i18n": {"en": "Incumbents"}, "sort_order": 0}}}, "south": {"name_i18n": {"en": "South ward"}, "sort_order": 0}}
    When the voter's ballot is open
    Then the candidate list headings should read    South ward    North ward
    And the subtype headings should read    Incumbents
    And the voter chooses Alice and challenges the ballot


P11a A custom election order lists City council before School board
    [Tags]    scope:election.presentation    scope:event.presentation
    Given a council election and a school board election for the same voter
    And the event setting "presentation.elections_order" is custom
    And the election City council setting "presentation.sort_order" is 0
    And the election School board setting "presentation.sort_order" is 1
    When the voter signs in with both elections open
    Then the election list should read    City council    School board
    When the voter opens the election "City council"
    Then the voter starts voting and chooses Alice and challenges the ballot

P11b Swapping the custom order lists School board before City council
    [Tags]    scope:election.presentation    scope:event.presentation
    Given a council election and a school board election for the same voter
    And the event setting "presentation.elections_order" is custom
    And the election City council setting "presentation.sort_order" is 1
    And the election School board setting "presentation.sort_order" is 0
    When the voter signs in with both elections open
    Then the election list should read    School board    City council
    When the voter opens the election "City council"
    Then the voter starts voting and chooses Alice and challenges the ballot

P12a Without an English translation the contest shows its plain description
    [Tags]    scope:contest
    Given a council election for Alice, Bob and Carol
    And the contest setting "description" is Choose one councillor.
    And the fixture leaves out the contest setting "presentation.i18n.en.description"
    When the voter's ballot is open
    Then the council contest description should read "Choose one councillor."
    And the voter chooses Alice and challenges the ballot

P12b Without any description the contest shows none
    [Tags]    scope:contest
    Given a council election for Alice, Bob and Carol
    And the contest setting "description" is ${EMPTY}
    And the fixture leaves out the contest setting "presentation.i18n.en.description"
    When the voter's ballot is open
    Then the council contest should show no description
    And the voter chooses Alice and challenges the ballot

P13a Round checkbox icons mark every candidate with a circle
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And the contest setting "presentation.candidates_icon_checkbox_policy" is round-checkbox
    When the voter's ballot is open
    Then the candidates should show round checkboxes
    And the voter chooses Alice and challenges the ballot

P13b Square checkbox icons mark every candidate with a box
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And the contest setting "presentation.candidates_icon_checkbox_policy" is square-checkbox
    When the voter's ballot is open
    Then the candidates should show square checkboxes
    And the voter chooses Alice and challenges the ballot

P14a Two columns lay the candidates out in two columns on a wide screen
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And the contest setting "presentation.columns" is 2
    When the voter's ballot is open
    Then the candidate column count should be 2
    And the voter chooses Alice and challenges the ballot

P14b One column lays the candidates out in one column
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And the contest setting "presentation.columns" is 1
    When the voter's ballot is open
    Then the candidate column count should be 1
    And the voter chooses Alice and challenges the ballot

P15a Subtypes are headed in their configured order
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation
    Given a council election with incumbent Alice and newcomer Bob on the north list
    And the contest setting "presentation.types_presentation" is {"north": {"name_i18n": {"en": "North ward"}, "sort_order": 0, "subtypes_presentation": {"incumbent": {"name_i18n": {"en": "Incumbents"}, "sort_order": 0}, "newcomer": {"name_i18n": {"en": "Newcomers"}, "sort_order": 1}}}}
    When the voter's ballot is open
    Then the subtype headings should read    Incumbents    Newcomers
    And the voter chooses Alice and challenges the ballot

P15b Swapping the subtypes' sort order swaps their headings
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation
    Given a council election with incumbent Alice and newcomer Bob on the north list
    And the contest setting "presentation.types_presentation" is {"north": {"name_i18n": {"en": "North ward"}, "sort_order": 0, "subtypes_presentation": {"incumbent": {"name_i18n": {"en": "Incumbents"}, "sort_order": 1}, "newcomer": {"name_i18n": {"en": "Newcomers"}, "sort_order": 0}}}}
    When the voter's ballot is open
    Then the subtype headings should read    Newcomers    Incumbents
    And the voter chooses Alice and challenges the ballot

P16a Unshuffled lists keep their configured order on every visit
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on three wards
    And the contest setting "presentation.shuffle_categories" is false
    When the voter's ballot is open
    And the voter opens the voting screen 8 times from the start screen
    Then every visit should list    South ward    East ward    North ward
    And the voter chooses Alice and challenges the ballot

P16b Shuffled lists keep their set but not their order across visits
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on three wards
    And the contest setting "presentation.shuffle_categories" is true
    When the voter's ballot is open
    And the voter opens the voting screen 8 times from the start screen
    Then every visit should list, in any order    South ward    East ward    North ward
    And the visits should have shown at least 2 different orders
    And the voter chooses Alice and challenges the ballot

P17a An election defaulting to French describes itself in French to an English reader
    [Tags]    scope:election.presentation
    Given a council election described in plain text and in French
    And the election setting "presentation.language_conf.default_language_code" is fr
    When the voter reaches the start screen
    Then the start screen description should read "Choisissez le conseil municipal."
    And the voter starts voting and chooses Alice and challenges the ballot

P17b An election defaulting to English falls back to its plain description
    [Tags]    scope:election.presentation
    Given a council election described in plain text and in French
    And the election setting "presentation.language_conf.default_language_code" is en
    When the voter reaches the start screen
    Then the start screen description should read "The council meets monthly."
    And the voter starts voting and chooses Alice and challenges the ballot

P18a One selection per type: two north candidates decode with the per-type error
    [Tags]    scope:contest.presentation
    Given a two-seat council election with Alice and Bob on the north list and Carol on the south list
    And the contest setting "presentation.max_selections_per_type" is 1
    When the voter's ballot is open
    And the voter selects Alice, Bob on each page until the review
    Then the review should show only Alice, Bob
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    errors=errors.implicit.maxSelectionsPerType

P18b No per-type limit: the same two north candidates decode without an error
    [Tags]    scope:contest.presentation
    Given a two-seat council election with Alice and Bob on the north list and Carol on the south list
    And the fixture leaves out the contest setting "presentation.max_selections_per_type"
    When the voter's ballot is open
    And the voter selects Alice, Bob on each page until the review
    Then the review should show only Alice, Bob
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    errors=none

P19a Radio selection: marking Bob after Alice replaces her
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And the contest setting "presentation.over_vote_policy" is allowed-with-msg
    And the contest setting "presentation.candidates_selection_policy" is radio
    When the voter's ballot is open
    And the voter marks Alice, Bob
    Then the marked options should be Bob
    And the voter selects Bob on each page until the review
    And the review should show only Bob
    And the voter challenges a ballot for Bob in Council seats

P19b Cumulative selection: marking Bob after Alice keeps both
    [Tags]    scope:contest.presentation
    Given a council election for Alice, Bob and Carol
    And the contest setting "presentation.over_vote_policy" is allowed-with-msg
    And the contest setting "presentation.candidates_selection_policy" is cumulative
    When the voter's ballot is open
    And the voter marks Alice, Bob
    Then the marked options should be Alice, Bob
    When the voter unmarks Alice
    And the voter selects Bob on each page until the review
    And the review should show only Bob
    And the voter challenges a ballot for Bob in Council seats

P21a A list named for shuffling shows its candidates in changing orders
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on the north list in no set order
    And the contest setting "presentation.shuffle_category_list" is ["north"]
    When the voter's ballot is open
    And the voter opens the voting screen 8 times from the start screen
    Then the visits should have listed the candidates Alice, Bob, Carol in at least 2 different orders
    And the voter chooses Alice and challenges the ballot

P21b A list not named for shuffling keeps one candidate order
    [Tags]    scope:contest.presentation
    Given a council election with Alice, Bob and Carol on the north list in no set order
    And the contest setting "presentation.shuffle_category_list" is []
    When the voter's ballot is open
    And the voter opens the voting screen 8 times from the start screen
    Then every visit should list the candidates Alice, Bob, Carol in one order
    And the voter chooses Alice and challenges the ballot

P20a A custom contest order reviews Council seats before Board seats
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And a second contest "Board seats" for Dan, Eve
    And the contests are ordered Council seats, then Board seats
    And the election setting "presentation.contests_order" is custom
    When the voter's ballot is open
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests    Council seats    Board seats
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P20b An alphabetical contest order reviews Board seats before Council seats
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And a second contest "Board seats" for Dan, Eve
    And the contests are ordered Council seats, then Board seats
    And the election setting "presentation.contests_order" is alphabetical
    When the voter's ballot is open
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests    Board seats    Council seats
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P20c A random contest order reviews both contests
    [Tags]    scope:election.presentation
    Given a council election for Alice, Bob and Carol
    And a second contest "Board seats" for Dan, Eve
    And the contests are ordered Council seats, then Board seats
    And the election setting "presentation.contests_order" is random
    When the voter's ballot is open
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests, in any order    Council seats    Board seats
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats


*** Keywords ***
A council election for Alice, Bob and Carol
    A synthetic election event with 1 eligible voters
    The event realm asks voters for a plain password
    A fresh browser session is opened for the voter

A council election with Alice, Bob and Carol on one candidate list
    A council election for Alice, Bob and Carol
    FOR    ${name}    IN    Alice    Bob    Carol
        The candidate ${name} setting "type" is council-list
    END

A council election with Alice and Bob on the north list and Carol on the south list
    A council election for Alice, Bob and Carol
    The candidate Alice setting "type" is north
    The candidate Alice setting "presentation.subtype" is incumbent
    The candidate Bob setting "type" is north
    The candidate Carol setting "type" is south

A council election with incumbent Alice and newcomer Bob on the north list
    A council election for Alice, Bob and Carol
    The candidate Alice setting "type" is north
    The candidate Alice setting "presentation.subtype" is incumbent
    The candidate Bob setting "type" is north
    The candidate Bob setting "presentation.subtype" is newcomer
    The candidate Carol setting "type" is south

A council election with Alice, Bob and Carol on three wards
    A council election for Alice, Bob and Carol
    The candidate Alice setting "type" is north
    The candidate Bob setting "type" is south
    The candidate Carol setting "type" is east
    The election setting "presentation.voting_screen_back_policy" is start-screen
    The contest setting "presentation.types_presentation" is {"south": {"name_i18n": {"en": "South ward"}, "sort_order": 0}, "east": {"name_i18n": {"en": "East ward"}, "sort_order": 1}, "north": {"name_i18n": {"en": "North ward"}, "sort_order": 2}}

A council election with Alice, Bob and Carol on the north list in no set order
    A council election for Alice, Bob and Carol
    FOR    ${name}    IN    Alice    Bob    Carol
        The candidate ${name} setting "type" is north
    END
    The contest setting "presentation.candidates_order" is custom
    The contest setting "presentation.shuffle_categories" is false
    The election setting "presentation.voting_screen_back_policy" is start-screen

A two-seat council election with Alice and Bob on the north list and Carol on the south list
    A council election with Alice and Bob on the north list and Carol on the south list
    The contest setting "max_votes" is 2
    The contest setting "presentation.under_vote_policy" is allowed

A council election described in plain text and in French
    A council election for Alice, Bob and Carol
    The election setting "presentation.start_screen_title_policy" is election
    The election setting "description" is The council meets monthly.
    The election setting "presentation.i18n.en.description" is ${EMPTY}
    The election setting "presentation.i18n.fr.description" is Choisissez le conseil municipal.

A council election with descriptions in English and French
    A council election for Alice, Bob and Carol
    The election setting "presentation.i18n.en.description" is Choose the city council.
    The election setting "presentation.i18n.fr.description" is Choisissez le conseil municipal.
    The contest setting "presentation.i18n.en.description" is Choose one councillor.
    The contest setting "presentation.i18n.fr.description" is Choisissez un conseiller.

A council election and a school board election for the same voter
    A council election for Alice, Bob and Carol
    A second election "School board" with a contest "Board seats" for Dan, Eve

The voter signs in with both elections open
    The administrator imports the election event
    The effective configuration is recorded in the log
    The administrator prepares the event and opens online voting in every election
    The voter signs in to the voting portal

The contests are ordered Council seats, then Board seats
    The contest Council seats setting "presentation.sort_order" is 0
    The contest Board seats setting "presentation.sort_order" is 1

The voter's ballot is open
    The administrator imports the event, prepares it and opens online voting
    The voter signs in to the voting portal
    The voter starts voting

The voter reaches the start screen
    The administrator imports the event, prepares it and opens online voting
    The voter signs in to the voting portal
    The voter opens the election's start screen

The voter starts voting and chooses Alice and challenges the ballot
    The voter starts voting
    The voter chooses Alice and challenges the ballot

The voter chooses Alice and challenges the ballot
    The voter selects Alice on each page until the review
    The review should show only Alice
    The voter challenges a ballot for Alice in Council seats

The voter challenges a ballot for ${selection}
    The voter challenges the ballot and downloads it
    The downloaded ballot should open correctly against the published election key
    Its ballot ID should be the one the review screen displayed
    The challenged ballot should select exactly ${selection}
