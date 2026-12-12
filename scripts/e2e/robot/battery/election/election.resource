# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Shared steps of the election and contest suites that need no stack.
...              The election is the battery's voting-load fixture with Alice, Bob and Carol.
...              That fixture hides strict contest policies (blank votes not allowed,
...              over-voting disabled, undervote alerts), so every selection case first
...              states each policy it relies on.
Library          ElectionRules.py

*** Keywords ***
A council contest with permissive policies where voters choose between ${min} and ${max} candidates
    a council contest with the candidates Alice, Bob and Carol
    the contest setting min_votes is ${min}
    the contest setting max_votes is ${max}
    the contest setting presentation.invalid_vote_policy is allowed
    the contest setting presentation.blank_vote_policy is allowed
    the contest setting presentation.under_vote_policy is allowed
    the contest setting presentation.over_vote_policy is allowed

A ranked contest with permissive policies where voters rank up to ${max} candidates
    A council contest with permissive policies where voters choose between 0 and ${max} candidates
    the contest setting counting_algorithm is instant-runoff
