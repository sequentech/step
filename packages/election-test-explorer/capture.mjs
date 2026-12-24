// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The PC-08 Voting Portal capture's names, shared by the local reader (index.mjs) and
// the Actions reader (actions.mjs). A module of its own: index.mjs loads actions.mjs
// while its own top-level await is pending, so actions.mjs must never import index.mjs.
export const BALLOT_CASE = "pc08-voting-portal-ballot"
export const BALLOT_CAPTURE = "ballot-screen.png"
export const CAPTURE_RUN = "Voting Portal capture"
