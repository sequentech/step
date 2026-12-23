-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Each tenant's staff certificate issuer key, in the signing service,
-- certifies its members' server-held keys (TOR 4.3.3). Its self-signed
-- certificate is kept once per tenant, for the key's active version. Written
-- and read by windmill only; not tracked in Hasura.
CREATE TABLE sequent_backend.signing_staff_ca (
    tenant_id uuid NOT NULL,
    key_version integer NOT NULL,
    public_point bytea NOT NULL,
    certificate_pem text NOT NULL,
    fingerprint_sha256 text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (tenant_id),
    CONSTRAINT signing_staff_ca_version CHECK (key_version >= 1),
    CONSTRAINT signing_staff_ca_p256_point
        CHECK (octet_length(public_point) = 65 AND get_byte(public_point, 0) = 4),
    CONSTRAINT signing_staff_ca_fingerprint_hex
        CHECK (fingerprint_sha256 ~ '^[0-9a-f]{64}$'),
    CONSTRAINT signing_staff_ca_of_its_tenant
        FOREIGN KEY (tenant_id) REFERENCES sequent_backend.tenant (id) ON DELETE CASCADE
);
REVOKE ALL ON sequent_backend.signing_staff_ca FROM PUBLIC;

-- A member key's staff certificate, made at its holder's first document
-- signature, with the issuer's certificate after it. The key's status is
-- the certificate's.
ALTER TABLE sequent_backend.signing_member_key
    ADD COLUMN certificate_pem text,
    ADD COLUMN certificate_chain_pem text,
    ADD COLUMN certificate_fingerprint_sha256 text,
    ADD CONSTRAINT signing_member_key_certificate CHECK ((
        (certificate_pem IS NULL) = (certificate_chain_pem IS NULL)
        AND (certificate_pem IS NULL) = (certificate_fingerprint_sha256 IS NULL)
        AND (certificate_fingerprint_sha256 IS NULL
             OR certificate_fingerprint_sha256 ~ '^[0-9a-f]{64}$')
    ) IS TRUE);

-- Only an officer's change of a key's status is logged as their change.
DROP TRIGGER IF EXISTS audit_change ON sequent_backend.signing_member_key;
CREATE TRIGGER audit_change
    AFTER UPDATE OF status, disabled_at, disabled_by, disabled_by_name, disabled_reason
    ON sequent_backend.signing_member_key
    FOR EACH ROW EXECUTE FUNCTION sequent_backend.audit_change();

-- A server-held key's document signature carries the key's staff
-- certificate, which a transmission's EML signature needs. Its other
-- signatures carry none.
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
            certificate_id IS NULL AND holder_sha256 IS NULL AND revocation_status IS NULL
            AND (certificate_pem IS NULL) = (chain_pem IS NULL)
            AND (certificate_pem IS NULL) = (fingerprint_sha256 IS NULL)
            AND (document_signature IS NULL OR certificate_pem IS NOT NULL)
            AND pdf_cms IS NULL
            AND algorithm = 'ecdsa-p256-sha256'
            AND octet_length(payload_signature) BETWEEN 8 AND 72
            AND (document_signature IS NULL OR octet_length(document_signature) BETWEEN 8 AND 72)
        END
    ) IS TRUE);
