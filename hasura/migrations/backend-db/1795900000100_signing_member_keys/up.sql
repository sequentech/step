-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Members' signing keys that a signing service holds for them. The platform
-- keeps each key only as the service handed it out, wrapped, with its public
-- point; one key per account of the tenant, made the first time its holder
-- signs. Written and read by windmill only; not tracked in Hasura.
CREATE TABLE sequent_backend.signing_member_key (
    id uuid NOT NULL DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    user_id text NOT NULL,
    public_point bytea NOT NULL,
    spki_sha256 text NOT NULL,
    wrapped_key bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (id),
    CONSTRAINT signing_member_key_one_per_user UNIQUE (tenant_id, user_id),
    CONSTRAINT signing_member_key_of_tenant UNIQUE (tenant_id, id),
    CONSTRAINT signing_member_key_one_per_key UNIQUE (tenant_id, spki_sha256),
    CONSTRAINT signing_member_key_p256_point
        CHECK (octet_length(public_point) = 65 AND get_byte(public_point, 0) = 4),
    CONSTRAINT signing_member_key_spki_sha256_hex
        CHECK (spki_sha256 ~ '^[0-9a-f]{64}$'),
    CONSTRAINT signing_member_key_wrapped
        CHECK (octet_length(wrapped_key) BETWEEN 1 AND 4096),
    CONSTRAINT signing_member_key_of_its_tenant
        FOREIGN KEY (tenant_id) REFERENCES sequent_backend.tenant (id) ON DELETE CASCADE
);
REVOKE ALL ON sequent_backend.signing_member_key FROM PUBLIC;

-- A signature by a member's server-held key carries no certificate: the key
-- it names is its holder's. Every other signature keeps its certificate.
ALTER TABLE sequent_backend.signing_approval
    ADD COLUMN member_key_id uuid,
    ALTER COLUMN certificate_id DROP NOT NULL,
    ALTER COLUMN certificate_pem DROP NOT NULL,
    ALTER COLUMN chain_pem DROP NOT NULL,
    ALTER COLUMN fingerprint_sha256 DROP NOT NULL,
    ALTER COLUMN holder_sha256 DROP NOT NULL,
    ALTER COLUMN revocation_status DROP NOT NULL,
    ADD CONSTRAINT signing_approval_with_its_member_key
        FOREIGN KEY (tenant_id, member_key_id)
        REFERENCES sequent_backend.signing_member_key (tenant_id, id),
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
