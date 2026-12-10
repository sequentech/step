# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     A disposable challenge ballot verifies only against its own opening.
...
...               Ada votes A for Mayor and X for Council on the town hall ballot. Each case
...               encrypts her challenge ballot with the release code and checks the verifier a
...               voter would use: an unchanged ballot verifies and keeps its ballot ID, a ballot
...               whose revealed opening was changed does not, and only the election key decrypts
...               it. These are the controls that make the verification in ballot-meaning.robot
...               meaningful.
Library           BallotAudit.py
Test Tags         lane-core    family:ballot-meaning    layer:core-library

*** Variables ***
&{Ada}            Mayor=A    Council=X
&{PACKED}         blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled
...               decline=enabled    encryption=multiple-contests
&{PER CONTEST}    blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled
...               decline=enabled    encryption=single-contest

*** Test Cases ***
A packed challenge ballot verifies and keeps its ballot ID
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot should be in the multiple-contests layout
    And the challenge ballot should verify with the ballot ID it was given

A per-contest challenge ballot verifies and keeps its ballot ID
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot should be in the single-contest layout
    And the challenge ballot should verify with the ballot ID it was given

A packed challenge ballot with a changed plaintext does not verify
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its plaintext changed should not verify

A packed challenge ballot with changed randomness does not verify
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its randomness changed should not verify

A per-contest challenge ballot with a changed plaintext does not verify
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its plaintext changed should not verify

A per-contest challenge ballot with changed randomness does not verify
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its randomness changed should not verify

Another trustee key does not decrypt a packed challenge ballot
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then a different trustee key should not decrypt the challenge ballot

Another trustee key does not decrypt a per-contest challenge ballot
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then a different trustee key should not decrypt the challenge ballot

A challenge ballot is not mistaken for one from another ballot style
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then a challenge ballot for another ballot style should not match the published one

Contests that allow over-votes publish the expanded-capacity packed layout
    Given the town hall ballot is published with    &{PACKED}
    Then the published ballot style should use the expanded-capacity packed layout
