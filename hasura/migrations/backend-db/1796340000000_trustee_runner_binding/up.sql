-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- The public keys a trustee runner whose keys are sealed to the HSM last
-- registered, through its authenticated registration, for the trustee row
-- of that id and name in that tenant. A new keys ceremony takes a sealed
-- trustee only while its row holds exactly these keys: the row's public
-- fields and annotations are editable, and a tenant reset restores older
-- ones, so they are no proof that the runner holds the keys.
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
