# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation     The release packed codec reacts to whole blank ballots and decline.
...
...               Ada's ordinary selection (A for Mayor, X for Council) is encoded twice by the
...               release packed encoder (encrypt.rs encode_to_plaintext_decoded_multi_contest),
...               under two publications that differ in one setting only. The example returns only
...               whether the two plaintexts are equal. This is codec output, not an effect a voter
...               sees: the packed layout carries the decline and whole-ballot blank bits only when
...               the setting is enabled. A display-only setting is the control that must not change
...               the encoding.
Library           BallotAudit.py
Test Tags         lane-core    family:ballot-meaning    layer:core-library

*** Variables ***
&{BASE}           blank votes=allowed    invalid votes=allowed    whole blank ballots=enabled
...               decline=enabled    encryption=multiple-contests

*** Test Cases ***
Decline enabled or disabled changes the release packed plaintext of Ada's same selection
    Ada's same selection should encode differently with "decline" enabled and disabled    &{BASE}

Whole blank ballots enabled or disabled changes the release packed plaintext of Ada's same selection
    Ada's same selection should encode differently with "whole blank ballots" enabled and disabled    &{BASE}

Cast confirmation on or off leaves the release packed plaintext of Ada's same selection unchanged
    Ada's same selection should encode the same with "cast confirmation" off and on    &{BASE}

Candidate order alphabetical or custom leaves the release packed plaintext of Ada's same selection unchanged
    Ada's same selection should encode the same with "candidate order" custom and alphabetical    &{BASE}
