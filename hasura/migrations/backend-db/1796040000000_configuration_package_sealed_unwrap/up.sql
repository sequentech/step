-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Private and not tracked in Hasura. The transport marker survives an expired
-- or consumed key, so an Action-staged upload cannot fall back to plaintext.
ALTER TABLE sequent_backend.configuration_package_staging
    ADD COLUMN unwrap_transport text,
    ADD COLUMN unwrap_owner text,
    ADD COLUMN unwrap_key_ciphertext bytea,
    ADD COLUMN unwrap_key_expires_at timestamptz,
    ADD CONSTRAINT configuration_package_staging_unwrap_transport
        CHECK ((unwrap_transport IS NULL AND unwrap_owner IS NULL) OR
               (unwrap_transport IS NOT DISTINCT FROM 'jwe-v1'
                AND unwrap_owner IS NOT NULL
                AND ((unwrapped_id IS NULL AND uploaded_by IS NULL) OR
                     (unwrapped_id IS NOT NULL AND uploaded_by IS NOT DISTINCT FROM unwrap_owner)))),
    ADD CONSTRAINT configuration_package_staging_unwrap_key
        CHECK ((unwrap_key_ciphertext IS NULL AND unwrap_key_expires_at IS NULL) OR
               (unwrap_key_ciphertext IS NOT NULL AND unwrap_key_expires_at IS NOT NULL
                AND unwrap_transport IS NOT DISTINCT FROM 'jwe-v1'
                AND unwrapped_id IS NULL
                AND octet_length(unwrap_key_ciphertext) BETWEEN 1 AND 4096));

CREATE INDEX configuration_package_staging_unwrap_key_expiry
    ON sequent_backend.configuration_package_staging (unwrap_key_expires_at)
    WHERE unwrap_key_expires_at IS NOT NULL;
