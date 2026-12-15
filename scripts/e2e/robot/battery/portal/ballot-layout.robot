# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Presentation companions: what the voting portal shows for ballot
...              presentation fields that other families only read back after import. P1-P11
...              each have their own event and voter; P12-P22 and S1-S2 read their own election
...              in one of three shared events (contest-looks, orders-and-languages, slates), each
...              imported and published once per run. The voter's choice stays fixed (Alice for Council
...              seats, and Dan where a second contest exists), so a case passes only when the
...              review lists exactly that choice and the challenged ballot, opened outside the
...              portal, selects exactly those stored candidate ids. Each pair of cases differs in
...              one field, and only the named screen element may differ between them.
Resource         voter-review.resource
Resource         shared-events.resource
Library          BallotLayout.py
Library          BallotBehaviour.py
Library          instructions.py
Test Teardown    Close the voter session and the fixture
Test Tags        lane-browser    companion    nightly    layer:portal-behaviour
Test Timeout     25 minutes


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
    [Tags]    scope:contest    shared-event:contest-looks
    Given the "Plain contest description" election of the shared contest-looks event
    When the voter opens the ballot of "Plain contest description"
    Then the council contest description should read "Choose one councillor."
    And the voter chooses Alice and challenges the ballot

P12b Without any description the contest shows none
    [Tags]    scope:contest    shared-event:contest-looks
    Given the "No contest description" election of the shared contest-looks event
    When the voter opens the ballot of "No contest description"
    Then the council contest should show no description
    And the voter chooses Alice and challenges the ballot

P13a Round checkbox icons mark every candidate with a circle
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "Round icons" election of the shared contest-looks event
    When the voter opens the ballot of "Round icons"
    Then the candidates should show round checkboxes
    And the voter chooses Alice and challenges the ballot

P13b Square checkbox icons mark every candidate with a box
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "Square icons" election of the shared contest-looks event
    When the voter opens the ballot of "Square icons"
    Then the candidates should show square checkboxes
    And the voter chooses Alice and challenges the ballot

P14a Two columns lay the candidates out in two columns on a wide screen
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "Two columns" election of the shared contest-looks event
    When the voter opens the ballot of "Two columns"
    Then the candidate column count should be 2
    And the voter chooses Alice and challenges the ballot

P14b One column lays the candidates out in one column
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "One column" election of the shared contest-looks event
    When the voter opens the ballot of "One column"
    Then the candidate column count should be 1
    And the voter chooses Alice and challenges the ballot

P15a Subtypes are headed in their configured order
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation    shared-event:contest-looks
    Given the "Subtypes in order" election of the shared contest-looks event
    When the voter opens the ballot of "Subtypes in order"
    Then the subtype headings should read    Incumbents    Newcomers
    And the voter chooses Alice and challenges the ballot

P15b Swapping the subtypes' sort order swaps their headings
    [Tags]    scope:contest.presentation.types_presentation.subtypes_presentation    shared-event:contest-looks
    Given the "Subtypes swapped" election of the shared contest-looks event
    When the voter opens the ballot of "Subtypes swapped"
    Then the subtype headings should read    Newcomers    Incumbents
    And the voter chooses Alice and challenges the ballot

P18a One selection per type: two north candidates decode with the per-type error
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "One per type" election of the shared contest-looks event
    When the voter opens the ballot of "One per type"
    And the voter selects Alice, Bob on each page until the review
    Then the review should show only Alice, Bob
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    errors=errors.implicit.maxSelectionsPerType

P18b No per-type limit: the same two north candidates decode without an error
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "No per-type limit" election of the shared contest-looks event
    When the voter opens the ballot of "No per-type limit"
    And the voter selects Alice, Bob on each page until the review
    Then the review should show only Alice, Bob
    And the voter challenges the ballot and it opens
    And the challenged ballot should read    selected=Alice, Bob    errors=none

P19a Radio selection: marking Bob after Alice replaces her
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "Radio marks" election of the shared contest-looks event
    When the voter opens the ballot of "Radio marks"
    And the voter marks Alice, Bob
    Then the marked options should be Bob
    And the voter selects Bob on each page until the review
    And the review should show only Bob
    And the voter challenges a ballot for Bob in Council seats

P19b Cumulative selection: marking Bob after Alice keeps both
    [Tags]    scope:contest.presentation    shared-event:contest-looks
    Given the "Cumulative marks" election of the shared contest-looks event
    When the voter opens the ballot of "Cumulative marks"
    And the voter marks Alice, Bob
    Then the marked options should be Alice, Bob
    When the voter unmarks Alice
    And the voter selects Bob on each page until the review
    And the review should show only Bob
    And the voter challenges a ballot for Bob in Council seats

P22a The ballot heads a candidate list and a subtype with their keys, not their configured names
    [Tags]    scope:contest.presentation.types_presentation
    ...       scope:contest.presentation.types_presentation.subtypes_presentation    shared-event:contest-looks
    Given the "Lists with configured names" election of the shared contest-looks event
    When the voter opens the ballot of "Lists with configured names"
    Then the candidate list headings should read    north    south
    And the subtype headings should read    incumbent
    And the voter chooses Alice and challenges the ballot

P22b Lists and subtypes configured without names are headed with the same keys
    [Tags]    scope:contest.presentation.types_presentation
    ...       scope:contest.presentation.types_presentation.subtypes_presentation    shared-event:contest-looks
    Given the "Lists without names" election of the shared contest-looks event
    When the voter opens the ballot of "Lists without names"
    Then the candidate list headings should read    north    south
    And the subtype headings should read    incumbent
    And the voter chooses Alice and challenges the ballot

P16a Unshuffled lists keep their configured order on every visit
    [Tags]    scope:contest.presentation    shared-event:orders-and-languages
    Given the "Lists unshuffled" election of the shared orders-and-languages event
    When the voter opens the ballot of "Lists unshuffled"
    And the voter opens the voting screen 8 times from the start screen
    Then every visit should list    South ward    East ward    North ward
    And the voter chooses Alice and challenges the ballot

P16b Shuffled lists keep their set but not their order across visits
    [Tags]    scope:contest.presentation    shared-event:orders-and-languages
    Given the "Lists shuffled" election of the shared orders-and-languages event
    When the voter opens the ballot of "Lists shuffled"
    And the voter opens the voting screen 8 times from the start screen
    Then every visit should list, in any order    South ward    East ward    North ward
    And the visits should have shown at least 2 different orders
    And the voter chooses Alice and challenges the ballot

P17a An election defaulting to French describes itself in French to an English reader
    [Tags]    scope:election.presentation    shared-event:orders-and-languages
    Given the "Default French" election of the shared orders-and-languages event
    When the voter reaches the start screen of "Default French"
    Then the start screen description should read "Choisissez le conseil municipal."
    And the voter starts voting and chooses Alice and challenges the ballot

P17b An election defaulting to English falls back to its plain description
    [Tags]    scope:election.presentation    shared-event:orders-and-languages
    Given the "Default English" election of the shared orders-and-languages event
    When the voter reaches the start screen of "Default English"
    Then the start screen description should read "The council meets monthly."
    And the voter starts voting and chooses Alice and challenges the ballot

P21a A list named for shuffling shows its candidates in changing orders
    [Tags]    scope:contest.presentation    shared-event:orders-and-languages
    Given the "North list shuffled" election of the shared orders-and-languages event
    When the voter opens the ballot of "North list shuffled"
    And the voter opens the voting screen 8 times from the start screen
    Then the visits should have listed the candidates Alice, Bob, Carol in at least 2 different orders
    And the voter chooses Alice and challenges the ballot

P21b A list not named for shuffling keeps one candidate order
    [Tags]    scope:contest.presentation    shared-event:orders-and-languages
    Given the "North list in place" election of the shared orders-and-languages event
    When the voter opens the ballot of "North list in place"
    And the voter opens the voting screen 8 times from the start screen
    Then every visit should list the candidates Alice, Bob, Carol in one order
    And the voter chooses Alice and challenges the ballot

P20a A custom contest order reviews Council seats before Board seats
    [Tags]    scope:election.presentation    shared-event:orders-and-languages
    Given the "Custom contest order" election of the shared orders-and-languages event
    When the voter opens the ballot of "Custom contest order"
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests    Council seats    Board seats
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P20b An alphabetical contest order reviews Board seats before Council seats
    [Tags]    scope:election.presentation    shared-event:orders-and-languages
    Given the "Alphabetical contest order" election of the shared orders-and-languages event
    When the voter opens the ballot of "Alphabetical contest order"
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests    Board seats    Council seats
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P20c A random contest order reviews both contests in the order the voter was shown them
    [Tags]    scope:election.presentation    shared-event:orders-and-languages    product:ovcs
    Given the "Random contest order" election of the shared orders-and-languages event
    When the voter opens the ballot of "Random contest order"
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests, in any order    Council seats    Board seats
    And the review should list the contests in the order the voting pages showed them
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

P20c A random contest order reviews both contests; only the set is asserted, the review does not shuffle
    [Tags]    scope:election.presentation    shared-event:orders-and-languages    product:release-10.1
    Given the "Random contest order" election of the shared orders-and-languages event
    When the voter opens the ballot of "Random contest order"
    And the voter selects Alice, Dan on each page until the review
    Then the review should list the contests, in any order    Council seats    Board seats
    And the voter challenges a ballot for Alice in Council seats, Dan in Board seats

S1a On a phone, slate candidate lists start collapsed when the election asks for it
    [Tags]    scope:election.annotations.sequent.slates    shared-event:slates
    Given the "Slate lists collapsed" election of the shared slates event
    And the voter uses a phone-sized screen
    When the voter opens the ballot of "Slate lists collapsed"
    Then every slate candidate list should be collapsed
    When the voter chooses the slate "Blue team"
    And the voter presses Next
    Then Next should lead to the review
    And the review should show only Alice
    And the voter challenges a ballot for Alice in Council seats

S1b On a phone, slate candidate lists start expanded when the election asks for it
    [Tags]    scope:election.annotations.sequent.slates    shared-event:slates
    Given the "Slate lists expanded" election of the shared slates event
    And the voter uses a phone-sized screen
    When the voter opens the ballot of "Slate lists expanded"
    Then every slate candidate list should be expanded
    When the voter chooses the slate "Blue team"
    And the voter presses Next
    Then Next should lead to the review
    And the review should show only Alice
    And the voter challenges a ballot for Alice in Council seats

S2 In a French-default election an English reader sees each slate card's id and its English name, or its French name when it has no English one
    [Tags]    scope:slate    shared-event:slates
    Given the "Slate names" election of the shared slates event
    When the voter opens the ballot of "Slate names"
    Then the slate cards should be    blue titled Blue team    green titled Équipe verte
    When the voter chooses the slate "Équipe verte"
    And the voter presses Next
    Then Next should lead to the review
    And the review should show only Bob
    And the voter challenges a ballot for Bob in Council seats


K1a With the kiosk channel offered, a voter signing in at the kiosk entry casts and the ballot is stored as kiosk
    [Tags]    scope:voting_channels    shared-event:slates
    Given the "Kiosk offered" election of the shared slates event
    When the voter signs in through the kiosk entry
    Then the election "Kiosk offered" should be listed as Open with a vote button
    When the voter opens the election "Kiosk offered"
    And the voter starts voting
    And the voter selects Alice on each page until the review
    And the voter casts the ballot from the review
    Then casting should lead to the receipt
    And the receipt for "Kiosk offered" should show a ballot ID
    And the ballot stored for "Kiosk offered" should be the receipt's, cast through the KIOSK channel

K1b A kiosk voter sees Not started and no vote button for the election that withholds kiosk voting
    [Tags]    scope:voting_channels    shared-event:slates    product:ovcs
    Given the "Kiosk withheld" election of the shared slates event
    When the voter signs in through the kiosk entry
    Then the election "Kiosk withheld" should be listed as Not started with no vote button
    And the election "Kiosk offered" should show the status Open
    And the stored ballots should be    Kiosk withheld holds 0 ballots

K1b With the kiosk channel withheld, the same kiosk sign-in lists the election as Closed with no vote button, so the portal offers no way to cast and nothing is stored
    [Tags]    scope:voting_channels    shared-event:slates    product:release-10.1
    Given the "Kiosk withheld" election of the shared slates event
    When the voter signs in through the kiosk entry
    Then the election "Kiosk withheld" should be listed as Closed with no vote button
    And the election "Kiosk offered" should show the status Open
    And the stored ballots should be    Kiosk withheld holds 0 ballots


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
    Each contest's instruction follows its selection limit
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
    The ballot ID shown on the review is noted
    The voter challenges the ballot and downloads it
    The downloaded ballot should open correctly against the published election key
    Its ballot ID should be the one the review screen displayed
    The challenged ballot should select exactly ${selection}

The contest-looks event
    [Documentation]    One election per value, each with its own Council seats contest for Alice, Bob and Carol.
    A council election "Plain contest description" with its contest "Council seats"
    In "Plain contest description", the contest setting "description" is Choose one councillor.
    In "Plain contest description", the fixture leaves out the contest setting "presentation.i18n.en.description"
    A council election "No contest description" with its contest "Council seats"
    In "No contest description", the contest setting "description" is ${EMPTY}
    In "No contest description", the fixture leaves out the contest setting "presentation.i18n.en.description"
    A council election "Round icons" with its contest "Council seats"
    In "Round icons", the contest setting "presentation.candidates_icon_checkbox_policy" is round-checkbox
    A council election "Square icons" with its contest "Council seats"
    In "Square icons", the contest setting "presentation.candidates_icon_checkbox_policy" is square-checkbox
    A council election "Two columns" with its contest "Council seats"
    In "Two columns", the contest setting "presentation.columns" is 2
    A council election "One column" with its contest "Council seats"
    In "One column", the contest setting "presentation.columns" is 1
    FOR    ${title}    ${first}    ${second}    IN
    ...    Subtypes in order    0    1
    ...    Subtypes swapped    1    0
        A council election "${title}" with its contest "Council seats"
        Incumbent Alice and newcomer Bob are on the north list of "${title}", Carol on the south list
        In "${title}", the contest setting "presentation.types_presentation" is {"north": {"name_i18n": {"en": "North ward"}, "sort_order": 0, "subtypes_presentation": {"incumbent": {"name_i18n": {"en": "Incumbents"}, "sort_order": ${first}}, "newcomer": {"name_i18n": {"en": "Newcomers"}, "sort_order": ${second}}}}}
    END
    A two-seat election "One per type" with Alice and Bob on the north list and Carol on the south list
    In "One per type", the contest setting "presentation.max_selections_per_type" is 1
    A two-seat election "No per-type limit" with Alice and Bob on the north list and Carol on the south list
    In "No per-type limit", the fixture leaves out the contest setting "presentation.max_selections_per_type"
    FOR    ${title}    ${policy}    IN    Radio marks    radio    Cumulative marks    cumulative
        A council election "${title}" with its contest "Council seats"
        In "${title}", the contest setting "presentation.over_vote_policy" is allowed-with-msg
        In "${title}", the contest setting "presentation.candidates_selection_policy" is ${policy}
    END
    A council election "Lists with configured names" with its contest "Council seats"
    Incumbent Alice and newcomer Bob are on the north list of "Lists with configured names", Carol on the south list
    In "Lists with configured names", the contest setting "presentation.types_presentation" is {"north": {"name": "North ward", "sort_order": 0, "subtypes_presentation": {"incumbent": {"name": "Incumbents", "sort_order": 0}}}, "south": {"name": "South ward", "sort_order": 1}}
    A council election "Lists without names" with its contest "Council seats"
    Incumbent Alice and newcomer Bob are on the north list of "Lists without names", Carol on the south list
    In "Lists without names", the contest setting "presentation.types_presentation" is {"north": {"sort_order": 0, "subtypes_presentation": {"incumbent": {"sort_order": 0}}}, "south": {"sort_order": 1}}

Incumbent Alice and newcomer Bob are on the north list of "${title}", Carol on the south list
    In "${title}", the candidate Alice setting "type" is north
    In "${title}", the candidate Alice setting "presentation.subtype" is incumbent
    In "${title}", the candidate Bob setting "type" is north
    In "${title}", the candidate Bob setting "presentation.subtype" is newcomer
    In "${title}", the candidate Carol setting "type" is south

A two-seat election "${title}" with Alice and Bob on the north list and Carol on the south list
    [Documentation]    No candidate has a subtype: the contest configures no subtypes_presentation,
    ...                and the portal lists a candidate with a subtype only under a configured one
    ...                (voting-portal AnswersList.tsx:168-180, :202-208, :263-265).
    A council election "${title}" with its contest "Council seats"
    In "${title}", the candidate Alice setting "type" is north
    In "${title}", the candidate Bob setting "type" is north
    In "${title}", the candidate Carol setting "type" is south
    In "${title}", the contest setting "max_votes" is 2
    In "${title}", the contest setting "presentation.under_vote_policy" is allowed

The orders-and-languages event
    [Documentation]    One election per value. Visits go back to the start screen, so those elections
    ...                send Back there.
    FOR    ${title}    ${shuffled}    IN    Lists unshuffled    false    Lists shuffled    true
        A council election "${title}" with its contest "Council seats"
        In "${title}", the candidate Alice setting "type" is north
        In "${title}", the candidate Bob setting "type" is south
        In "${title}", the candidate Carol setting "type" is east
        In "${title}", the election setting "presentation.voting_screen_back_policy" is start-screen
        In "${title}", the contest setting "presentation.types_presentation" is {"south": {"name_i18n": {"en": "South ward"}, "sort_order": 0}, "east": {"name_i18n": {"en": "East ward"}, "sort_order": 1}, "north": {"name_i18n": {"en": "North ward"}, "sort_order": 2}}
        In "${title}", the contest setting "presentation.shuffle_categories" is ${shuffled}
    END
    FOR    ${title}    ${language}    IN    Default French    fr    Default English    en
        A council election "${title}" with its contest "Council seats"
        In "${title}", the election setting "presentation.start_screen_title_policy" is election
        In "${title}", the election setting "description" is The council meets monthly.
        In "${title}", the election setting "presentation.i18n.en.description" is ${EMPTY}
        In "${title}", the election setting "presentation.i18n.fr.description" is Choisissez le conseil municipal.
        In "${title}", the election setting "presentation.language_conf.default_language_code" is ${language}
    END
    FOR    ${title}    ${lists}    IN    North list shuffled    ["north"]    North list in place    []
        A council election "${title}" with its contest "Council seats"
        FOR    ${name}    IN    Alice    Bob    Carol
            In "${title}", the candidate ${name} setting "type" is north
        END
        In "${title}", the contest setting "presentation.candidates_order" is custom
        In "${title}", the contest setting "presentation.shuffle_categories" is false
        In "${title}", the election setting "presentation.voting_screen_back_policy" is start-screen
        In "${title}", the contest setting "presentation.shuffle_category_list" is ${lists}
    END
    FOR    ${title}    ${order}    IN    Custom contest order    custom    Alphabetical contest order    alphabetical
    ...    Random contest order    random
        A council election "${title}" with its contest "Council seats"
        In "${title}", a second contest "Board seats" for Dan, Eve
        In "${title}", the contest Council seats setting "presentation.sort_order" is 0
        In "${title}", the contest Board seats setting "presentation.sort_order" is 1
        In "${title}", the election setting "presentation.contests_order" is ${order}
    END

The slates event
    [Documentation]    Blue team is Alice, Green team is Bob. Every slate is named in its election's
    ...                default language, as import requires (sequent-core slates/election.rs:85-112):
    ...                "Slate names" defaults to French and names Green team only in French.
    ...                The kiosk pair shares this event: the event offers the kiosk channel and
    ...                only "Kiosk offered" does; K1a is the event's only cast.
    FOR    ${title}    ${lists}    IN    Slate lists collapsed    collapsed    Slate lists expanded    expanded
        A council election "${title}" with its contest "Council seats"
        In "${title}", the slate configuration is {"version": 1, "mobile_candidate_lists": "${lists}", "slates": [{"id": "blue", "name": {"en": "Blue team"}, "members": {"{contest}": ["{Alice}"]}}, {"id": "green", "name": {"en": "Green team"}, "members": {"{contest}": ["{Bob}"]}}]}
    END
    A council election "Slate names" with its contest "Council seats"
    In "Slate names", the election setting "presentation.language_conf.default_language_code" is fr
    In "Slate names", the slate configuration is {"version": 1, "mobile_candidate_lists": "expanded", "slates": [{"id": "blue", "name": {"en": "Blue team", "fr": "Équipe bleue"}, "members": {"{contest}": ["{Alice}"]}}, {"id": "green", "name": {"fr": "Équipe verte"}, "members": {"{contest}": ["{Bob}"]}}]}
    FOR    ${title}    ${kiosk}    IN    Kiosk offered    true    Kiosk withheld    false
        A council election "${title}" with its contest "Council seats"
        In "${title}", the election setting "voting_channels.kiosk" is ${kiosk}
        In "${title}", the election setting "presentation.cast_vote_confirm" is false
        In "${title}", the election setting "presentation.cast_vote_gold_level" is no-gold-level
    END
    The event offers the kiosk channel and opens it with online voting
