// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Whether a new ballot can be started: sequent-core's rule, shared with the
// backend's vote notifications so both agree on when a voter has finished.
// The server checks grace at submission.
export {isElectionOpenForVoting} from "@sequentech/ui-core"
