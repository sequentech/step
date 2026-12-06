-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Dropping the table discards the delivery record of every notification,
-- pending ones included. Export what a reconciliation needs first.
DROP TABLE IF EXISTS sequent_backend.notification_outbox;
