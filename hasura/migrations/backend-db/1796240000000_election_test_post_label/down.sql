-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DROP TRIGGER IF EXISTS area_contest_test_post_label ON sequent_backend.area_contest;
DROP TRIGGER IF EXISTS election_test_post_label ON sequent_backend.election;
DROP FUNCTION IF EXISTS sequent_backend.check_test_election_post_label();
