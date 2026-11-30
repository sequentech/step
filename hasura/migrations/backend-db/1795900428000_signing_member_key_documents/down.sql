-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

DROP TRIGGER IF EXISTS audit_change ON sequent_backend.signing_member_key;
DELETE FROM sequent_backend.signing_approval
    WHERE member_key_id IS NOT NULL AND document_signature IS NOT NULL;
ALTER TABLE sequent_backend.signing_approval
    DROP CONSTRAINT signing_approval_evidence,
    ADD CONSTRAINT signing_approval_evidence CHECK ((
        CASE WHEN member_key_id IS NULL THEN
            (certificate_id IS NULL) = (certificate_pem IS NULL)
            AND (certificate_id IS NULL) = (chain_pem IS NULL)
            AND (certificate_id IS NULL) = (fingerprint_sha256 IS NULL)
            AND (certificate_id IS NULL) = (holder_sha256 IS NULL)
            AND (certificate_id IS NULL) = (revocation_status IS NULL)
        ELSE
            certificate_id IS NULL AND certificate_pem IS NULL AND chain_pem IS NULL
            AND fingerprint_sha256 IS NULL AND holder_sha256 IS NULL
            AND revocation_status IS NULL
            AND document_signature IS NULL AND pdf_cms IS NULL
            AND algorithm = 'ecdsa-p256-sha256'
            AND octet_length(payload_signature) BETWEEN 8 AND 72
        END
    ) IS TRUE);
ALTER TABLE sequent_backend.signing_member_key
    DROP CONSTRAINT signing_member_key_disabled,
    DROP CONSTRAINT signing_member_key_status,
    DROP COLUMN disabled_reason,
    DROP COLUMN disabled_by_name,
    DROP COLUMN disabled_by,
    DROP COLUMN disabled_at,
    DROP COLUMN status;
