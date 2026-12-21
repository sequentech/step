-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Don't turn pending Action-issued documents into legacy plaintext uploads
-- on rollback. Existing signed ZIP/credential pointers must stay usable.
DO $rollback$
BEGIN
    IF EXISTS (
        SELECT 1 FROM sequent_backend.configuration_package_staging
        WHERE unwrap_transport = 'jwe-v1' AND unwrapped_id IS NULL
    ) THEN
        RAISE EXCEPTION 'Remove pending sealed staging documents before rolling back configuration package unwrap';
    END IF;
END
$rollback$;

DROP INDEX sequent_backend.configuration_package_staging_unwrap_key_expiry;

ALTER TABLE sequent_backend.configuration_package_staging
    DROP CONSTRAINT configuration_package_staging_unwrap_key,
    DROP CONSTRAINT configuration_package_staging_unwrap_transport,
    DROP COLUMN unwrap_key_expires_at,
    DROP COLUMN unwrap_key_ciphertext,
    DROP COLUMN unwrap_owner,
    DROP COLUMN unwrap_transport;
