-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- sequentech/meta#15627: the password and OTP credentials an enrollment
-- sends with an application (the applicant's password hash and salt) leave
-- `annotations`, which admin-user, application-read and application-write
-- select through Hasura, for this column, which no Hasura role selects,
-- inserts or updates; only windmill reads it, to set the applicant's chosen
-- password when a reviewer approves the application. An acceptance clears
-- it. Additive: existing rows are not changed here.
ALTER TABLE sequent_backend.applications ADD COLUMN credentials jsonb;

COMMENT ON COLUMN sequent_backend.applications.credentials IS
    'Credentials (password hash and salt, OTP setup) to set on the voter when a reviewer approves a pending or rejected application. Backend only: no Hasura role may select it (meta#15627).';
