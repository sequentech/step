# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     A disposable challenge ballot verifies only against its own opening.
...
...               Ada votes A for Mayor and X for Council on the town hall ballot. Each case
...               encrypts her challenge ballot with the product's code and checks the verifier a
...               voter would use: an unchanged ballot verifies and keeps its ballot ID, a ballot
...               whose revealed opening was changed does not, and only the election key decrypts
...               it. These are the controls that make the verification in ballot-meaning.robot
...               meaningful. The swapped ciphertext, second Naor-Yung ciphertext and proof
...               cases, and the legacy packed layout case, need the OVCS ballot cryptography
...               and audit tool operations (product:ovcs).
Library           BallotAudit.py
Test Tags         lane-core    family:ballot-meaning    layer:core-library

*** Variables ***
&{Ada}            Mayor=A    Council=X
&{PACKED}         blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled
...               decline=enabled    encryption=multiple-contests
&{PACKED NO OVER-VOTES}    blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled
...               decline=enabled    encryption=multiple-contests    over-votes=not-allowed-with-msg-and-alert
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

A packed challenge ballot with a ciphertext component swapped does not verify
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its ciphertext changed should not verify

A packed challenge ballot with its second Naor-Yung ciphertext swapped does not verify
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its second-ciphertext changed should not verify

A packed challenge ballot with its proof commitments swapped does not verify
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PACKED}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its proof changed should not verify

A per-contest challenge ballot with a ciphertext component swapped does not verify
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its ciphertext changed should not verify

A per-contest challenge ballot with its second Naor-Yung ciphertext swapped does not verify
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its second-ciphertext changed should not verify

A per-contest challenge ballot with its proof commitments swapped does not verify
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PER CONTEST}
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot with its proof changed should not verify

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

Contests that allow over-votes publish the expanded-capacity packed layout
    Given the town hall ballot is published with    &{PACKED}
    Then the published ballot style should use the expanded-capacity packed layout

Contests that refuse over-votes publish the legacy packed layout and Ada's challenge ballot verifies in it
    [Tags]    product:ovcs
    Given the town hall ballot is published with    &{PACKED NO OVER-VOTES}
    Then the published ballot style should use the legacy packed layout
    When Ada marks the ballot as intended    ${Ada}
    And Ada encrypts a challenge ballot
    Then the challenge ballot should be in the multiple-contests layout
    And the challenge ballot should verify with the ballot ID it was given
