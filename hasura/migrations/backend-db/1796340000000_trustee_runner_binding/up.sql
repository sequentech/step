-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Which trustees of a tenant are managed by an HSM runner: written the first
-- time the runner's authenticated registration is accepted, never by an
-- admin, an import or the trustee's editable fields (its annotations and
-- public keys), which are no proof of who holds its keys. Keyed by the name
-- the runner's token names; trustee_id is the row it last registered.
--
-- A tenant reset keeps it (the trustee rows it restores may be older, and
-- relabelled ones would otherwise escape the check); deleting the tenant
-- deletes it. No foreign key to the trustee: the reset deletes and restores
-- the trustee rows. Not tracked in Hasura.
CREATE TABLE sequent_backend.trustee_runner_identity (
    tenant_id uuid NOT NULL
        REFERENCES sequent_backend.tenant (id) ON DELETE CASCADE,
    trustee_name text NOT NULL CHECK (btrim(trustee_name) <> ''),
    trustee_id uuid NOT NULL,
    first_registered_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, trustee_name)
);

CREATE INDEX trustee_runner_identity_trustee_id
    ON sequent_backend.trustee_runner_identity (tenant_id, trustee_id);

-- The public keys a trustee runner whose keys are sealed to the HSM last
-- registered, through its authenticated registration, for the trustee row
-- of that id and name in that tenant: its acknowledgement of the current
-- keys. A new keys ceremony takes a runner-managed or HSM-declared trustee
-- only while its row holds exactly these keys.
--
-- Written by windmill's registration only; not tracked in Hasura. A tenant
-- reset empties it and never restores it (the runners register again); a
-- trustee's or a tenant's deletion deletes its rows.
CREATE TABLE sequent_backend.trustee_runner_binding (
    tenant_id uuid NOT NULL
        REFERENCES sequent_backend.tenant (id) ON DELETE CASCADE,
    trustee_id uuid NOT NULL
        REFERENCES sequent_backend.trustee (id) ON DELETE CASCADE,
    trustee_name text NOT NULL CHECK (btrim(trustee_name) <> ''),
    signing_public_key text NOT NULL CHECK (signing_public_key <> ''),
    share_encryption_public_key text NOT NULL
        CHECK (share_encryption_public_key <> ''),
    registered_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, trustee_id)
);

CREATE INDEX trustee_runner_binding_trustee_id
    ON sequent_backend.trustee_runner_binding (trustee_id);

-- Only their owner (the backend services) reads or writes them, as for the
-- reset's own tables.
REVOKE ALL ON sequent_backend.trustee_runner_identity FROM PUBLIC;
REVOKE ALL ON sequent_backend.trustee_runner_binding FROM PUBLIC;
