-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Dropping the table discards the voter events not yet published. Empty it
-- first by letting relay_voter_event_outbox drain it.
DROP TABLE IF EXISTS sequent_backend.voter_event_outbox;
