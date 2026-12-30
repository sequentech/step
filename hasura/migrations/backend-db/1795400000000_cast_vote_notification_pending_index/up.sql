-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- It built an index on the notification states kept in the annotations of the
-- votes. The states have columns of their own since
-- 1796400000000_cast_vote_notification_columns, which drops that index, so it
-- is no longer built: it would only keep casts waiting.
SELECT 1;
