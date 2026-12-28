-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The earlier schema has no 'superseded': a set-aside record becomes
-- 'cancelled', kept with its note. The previous version parses neither status;
-- README.md says what to do with such sessions before going back.
UPDATE sequent_backend.tally_session_resolution
    SET status = 'cancelled'
    WHERE status = 'superseded';

ALTER TABLE sequent_backend.tally_session_resolution
    DROP CONSTRAINT valid_status;

ALTER TABLE sequent_backend.tally_session_resolution
    ADD CONSTRAINT valid_status
        CHECK (status IN ('pending', 'resolved', 'cancelled'));
