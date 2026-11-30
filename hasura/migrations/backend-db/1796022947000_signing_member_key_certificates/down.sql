-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The earlier check holds for new rows only: the server-held approvals that
-- carry a certificate or an EML signature stay, as signing evidence.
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
    ) IS TRUE) NOT VALID;

DROP TRIGGER IF EXISTS audit_change ON sequent_backend.signing_member_key;
CREATE TRIGGER audit_change AFTER UPDATE ON sequent_backend.signing_member_key
    FOR EACH ROW EXECUTE FUNCTION sequent_backend.audit_change();

ALTER TABLE sequent_backend.signing_member_key
    DROP CONSTRAINT signing_member_key_certificate,
    DROP COLUMN certificate_fingerprint_sha256,
    DROP COLUMN certificate_chain_pem,
    DROP COLUMN certificate_pem;

DROP TABLE sequent_backend.signing_staff_ca;
