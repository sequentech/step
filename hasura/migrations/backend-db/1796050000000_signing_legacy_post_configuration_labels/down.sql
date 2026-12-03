-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- A Post's request without election_id only ever had a label from up.sql.
UPDATE sequent_backend.signing_request
   SET permission_label = NULL
 WHERE action = 'approve-configuration'
   AND election_id IS NULL
   AND scope_key LIKE '|||%'
   AND scope_key <> '|||event';
