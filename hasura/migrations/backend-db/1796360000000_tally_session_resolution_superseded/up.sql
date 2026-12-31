-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- A tie-break record set aside ('superseded'): an earlier decision of the
-- same contest changed, or the tie it waited for no longer comes up. It is
-- kept for the audit trail and never applied; the tally asks again in a new
-- record.
ALTER TABLE sequent_backend.tally_session_resolution
    DROP CONSTRAINT valid_status;

ALTER TABLE sequent_backend.tally_session_resolution
    ADD CONSTRAINT valid_status
        CHECK (status IN ('pending', 'resolved', 'cancelled', 'superseded'));
