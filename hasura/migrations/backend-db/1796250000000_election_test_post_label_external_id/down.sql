-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- No-op: the previous definition read a column that does not exist, and
-- 1796240000000_election_test_post_label's down drops the function.
SELECT 1;
