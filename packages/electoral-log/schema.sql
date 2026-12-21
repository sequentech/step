-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

BEGIN;
-- Serializes concurrent initializations of the database.
SELECT pg_advisory_xact_lock(7307648119525449473);
-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only
-- `id` keys a log's rows in this database. `uid` identifies the log wherever it is
-- stored: checkpoints and leaf commitments name it, so a log copied to another
-- database keeps its checkpoints. A sealed log takes no more leaves.
CREATE TABLE IF NOT EXISTS trellis_logs (
    id BIGSERIAL PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    uid UUID NOT NULL DEFAULT gen_random_uuid(),
    size BIGINT NOT NULL DEFAULT 0 CHECK (size >= 0),
    root BYTEA NOT NULL DEFAULT '\xe3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855' CHECK (octet_length(root) = 32),
    sealed_at TIMESTAMPTZ
);
-- Logs created before subtrees were stored gain the empty root here, which marks them
-- for a rebuild from their leaves before they are read or extended.
ALTER TABLE trellis_logs ADD COLUMN IF NOT EXISTS root BYTEA NOT NULL DEFAULT '\xe3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855' CHECK (octet_length(root) = 32);
ALTER TABLE trellis_logs ADD COLUMN IF NOT EXISTS uid UUID NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE trellis_logs ADD COLUMN IF NOT EXISTS sealed_at TIMESTAMPTZ;
CREATE UNIQUE INDEX IF NOT EXISTS trellis_logs_uid ON trellis_logs (uid);
CREATE TABLE IF NOT EXISTS trellis_leaves (
    log_id BIGINT NOT NULL REFERENCES trellis_logs(id) ON DELETE CASCADE,
    leaf_index BIGINT NOT NULL CHECK (leaf_index >= 0),
    source_id BIGINT NOT NULL,
    hash BYTEA NOT NULL CHECK (octet_length(hash) = 32),
    PRIMARY KEY (log_id, leaf_index),
    UNIQUE (log_id, source_id)
);
-- Hash of the perfect subtree covering leaves [idx * 2^level, (idx + 1) * 2^level).
CREATE TABLE IF NOT EXISTS trellis_nodes (
    log_id BIGINT NOT NULL REFERENCES trellis_logs(id) ON DELETE CASCADE,
    level SMALLINT NOT NULL CHECK (level BETWEEN 1 AND 63),
    idx BIGINT NOT NULL CHECK (idx >= 0),
    hash BYTEA NOT NULL CHECK (octet_length(hash) = 32),
    PRIMARY KEY (log_id, level, idx)
);

CREATE TABLE IF NOT EXISTS electoral_log_boards (
    board_name TEXT PRIMARY KEY REFERENCES trellis_logs(name) ON DELETE CASCADE CHECK (board_name <> '')
);

CREATE TABLE IF NOT EXISTS electoral_log_messages (
    id BIGSERIAL PRIMARY KEY,
    board_name TEXT NOT NULL REFERENCES electoral_log_boards(board_name) ON DELETE CASCADE,
    delivery_id TEXT NOT NULL CHECK (delivery_id <> ''),
    created BIGINT NOT NULL,
    sender_pk TEXT NOT NULL,
    statement_timestamp BIGINT NOT NULL,
    statement_kind TEXT NOT NULL,
    message BYTEA NOT NULL,
    version TEXT NOT NULL,
    user_id TEXT,
    username TEXT,
    election_id TEXT,
    area_id TEXT,
    ballot_id TEXT,
    UNIQUE (board_name, delivery_id)
);
-- The signed statement's event type (USER, SYSTEM) and log type (INFO, ERROR),
-- copied out of `message` so that lists can filter by them. They are not part of
-- a record's commitment.
-- An ALTER TABLE locks its table out even when it changes nothing, and the schema
-- can be applied again while votes are appended: each runs only when its columns are
-- missing.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                   WHERE table_schema = current_schema() AND table_name = 'electoral_log_messages'
                     AND column_name = 'log_type') THEN
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS event_type TEXT;
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS log_type TEXT;
    END IF;
END;
$$;
-- The ballot a cast-vote record carries and the status a ballot-status record
-- gives it (`BallotColumns`). Unlike the types above, they are part of the
-- record's commitment: its leaf is in format v3. Ballots are encrypted or sealed,
-- so their content is stored uncompressed.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                   WHERE table_schema = current_schema() AND table_name = 'electoral_log_messages'
                     AND column_name = 'ballot_status') THEN
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS ballot_format TEXT;
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS ballot_content TEXT;
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS voter_signature BYTEA;
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS voting_channel TEXT;
        ALTER TABLE electoral_log_messages ADD COLUMN IF NOT EXISTS ballot_status TEXT
            CHECK (ballot_status IN ('valid', 'pending', 'rejected'));
        ALTER TABLE electoral_log_messages ALTER COLUMN ballot_content SET STORAGE EXTERNAL;
    END IF;
    -- A record with a ballot of up to about 5 KB stays in its row: moving the ballot
    -- out to the TOAST table costs every vote another insert, index entry and read.
    IF NOT EXISTS (SELECT 1 FROM pg_class WHERE oid = 'electoral_log_messages'::regclass
                   AND reloptions @> ARRAY['toast_tuple_target=8160']) THEN
        ALTER TABLE electoral_log_messages SET (toast_tuple_target = 8160);
    END IF;
END;
$$;
CREATE INDEX IF NOT EXISTS electoral_log_board_cursor ON electoral_log_messages (board_name, id);
CREATE INDEX IF NOT EXISTS electoral_log_cast_vote ON electoral_log_messages (board_name, statement_kind, election_id, id);
CREATE INDEX IF NOT EXISTS electoral_log_voter ON electoral_log_messages (board_name, user_id, ballot_id, id);
CREATE INDEX IF NOT EXISTS electoral_log_created ON electoral_log_messages (board_name, created, id);
-- Ballot box: cast votes stored only in the electoral log. Each election event
-- spreads its voters over a fixed set of ballot boards, listed here and created
-- with its ballot box; a voter's records are always on the same board. A vote is
-- accepted when its cast-vote record, which carries the ballot in its ballot
-- columns, commits to its board in the transaction that counts it in
-- `ballot_box_voter`. A later status is a `BallotStatusChanged` record on the
-- same board. No other table holds a cast ballot.
CREATE TABLE IF NOT EXISTS ballot_box_board (
    election_event_id UUID NOT NULL,
    board_index INTEGER NOT NULL CHECK (board_index >= 0),
    board_name TEXT NOT NULL UNIQUE REFERENCES electoral_log_boards(board_name) ON DELETE CASCADE,
    PRIMARY KEY (election_event_id, board_index)
);
-- A cast-vote record is the record with a ballot's content; a status record has
-- only its status. Ballot boards hold no other records, so their election and area
-- are UUIDs.
CREATE INDEX IF NOT EXISTS electoral_log_ballot_area ON electoral_log_messages
    (board_name, (election_id::uuid), (area_id::uuid), user_id, id DESC)
    WHERE ballot_content IS NOT NULL;
-- By Ballot ID first: the check that a batch's Ballot IDs are not cast yet looks
-- each one up on every board of the event at once.
CREATE INDEX IF NOT EXISTS electoral_log_ballot_id ON electoral_log_messages
    (ballot_id, board_name) WHERE ballot_content IS NOT NULL;
-- Ballots accepted as pending, for the review of those still pending.
CREATE INDEX IF NOT EXISTS electoral_log_ballot_pending ON electoral_log_messages (board_name, id)
    WHERE ballot_content IS NOT NULL AND ballot_status = 'pending';
CREATE INDEX IF NOT EXISTS electoral_log_ballot_status ON electoral_log_messages
    (board_name, user_id, ballot_id, id DESC)
    WHERE ballot_content IS NULL AND ballot_status IS NOT NULL;
-- The cast votes of every event, as the ballot box's readers see them: one row
-- per cast-vote record, with the ballot's UUID from its delivery ID
-- (`ballot-box:<event>:<uuid>`) and its status from its latest record. `seq` is
-- the record's ID, which orders a voter's votes since they share a board.
-- Replaced only when its version changes: replacing a view locks out its readers
-- until the schema's transaction commits, and votes read it while they hold locks
-- that the rest of the schema waits for. Bump the version with any change.
DO $view$
BEGIN
    IF obj_description(to_regclass('cast_vote_records'), 'pg_class')
       IS DISTINCT FROM 'cast_vote_records v1' THEN
        EXECUTE $sql$
CREATE OR REPLACE VIEW cast_vote_records AS
SELECT b.election_event_id,
       m.id AS seq,
       split_part(m.delivery_id, ':', 3)::uuid AS id,
       m.ballot_id,
       m.election_id::uuid AS election_id,
       m.area_id::uuid AS area_id,
       m.user_id AS voter_id,
       m.ballot_format AS format,
       m.ballot_content AS content,
       m.voter_signature,
       m.voting_channel,
       COALESCE(latest.ballot_status, m.ballot_status) AS status,
       m.ballot_status AS cast_status,
       m.username,
       to_timestamp(m.created) AS accepted_at,
       m.board_name
FROM ballot_box_board b
JOIN electoral_log_messages m ON m.board_name = b.board_name AND m.ballot_content IS NOT NULL
LEFT JOIN LATERAL (
    SELECT s.ballot_status FROM electoral_log_messages s
    WHERE s.board_name = m.board_name AND s.user_id = m.user_id
      AND s.ballot_id = m.ballot_id AND s.ballot_content IS NULL
      AND s.ballot_status IS NOT NULL
    ORDER BY s.id DESC LIMIT 1
) latest ON true
$sql$;
        COMMENT ON VIEW cast_vote_records IS 'cast_vote_records v1';
    END IF;
END;
$view$;
CREATE TABLE IF NOT EXISTS ballot_box_voter (
    election_event_id UUID NOT NULL,
    election_id UUID NOT NULL,
    voter_id TEXT NOT NULL,
    area_id UUID NOT NULL,
    votes INTEGER NOT NULL CHECK (votes >= 0),
    last_ballot_id TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (election_event_id, election_id, voter_id)
) PARTITION BY LIST (election_event_id);
-- Lease that lets one sequencer at a time work on an event's privacy queues.
CREATE TABLE IF NOT EXISTS ballot_box_sequencer (
    election_event_id UUID PRIMARY KEY,
    holder TEXT NOT NULL,
    lease_until TIMESTAMPTZ NOT NULL
);
-- Ballots the ballot box received at review and signed a receipt for, under the event's
-- signed-by-ballot-box receipts policy. `ballot_id` is the receipt's short Ballot ID and
-- `ballot_hash` the ballot's hash as the voter sent it, which is the `ballot_id` of the
-- ballot once cast. Casting a received ballot appends its cast-vote record and marks it
-- cast in the same transaction.
CREATE TABLE IF NOT EXISTS ballot_box_received (
    election_event_id UUID NOT NULL,
    id UUID NOT NULL DEFAULT gen_random_uuid(),
    ballot_id TEXT NOT NULL CHECK (ballot_id <> ''),
    election_id UUID NOT NULL,
    area_id UUID NOT NULL,
    voter_id TEXT NOT NULL CHECK (voter_id <> ''),
    ballot_hash TEXT NOT NULL CHECK (ballot_hash <> ''),
    content TEXT NOT NULL,
    voter_signing_pk TEXT NOT NULL,
    voter_ballot_signature TEXT NOT NULL,
    received_at TIMESTAMPTZ NOT NULL,
    key_id TEXT NOT NULL,
    received_signature TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'received' CHECK (status IN ('received', 'cast', 'audited')),
    cast_at TIMESTAMPTZ,
    cast_signature TEXT,
    cast_receipt_signature TEXT,
    PRIMARY KEY (election_event_id, id),
    -- A Ballot ID names one ballot in its election event.
    UNIQUE (election_event_id, ballot_id),
    -- Receiving the same ballot again answers with the stored receipt.
    UNIQUE (election_event_id, election_id, voter_id, ballot_hash),
    CHECK (
        (status = 'cast') = (cast_at IS NOT NULL)
        AND (cast_signature IS NULL) = (cast_receipt_signature IS NULL)
        AND (cast_signature IS NULL OR status = 'cast')
    )
) PARTITION BY LIST (election_event_id);
-- Seals of ballot boxes, the ballots of one election's area. A box with a seal, sealed
-- or failed, takes no more writes. A seal is stored with its record on the event's board
-- in one transaction, and never changes.
CREATE TABLE IF NOT EXISTS ballot_box_seal (
    election_event_id UUID NOT NULL,
    election_id UUID NOT NULL,
    area_id UUID NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('sealed', 'failed')),
    -- SHA-512 of the manifest.
    seal_hash BYTEA CHECK (octet_length(seal_hash) = 64),
    manifest BYTEA,
    ballots_in_box BIGINT CHECK (ballots_in_box >= 0),
    ballots_counted BIGINT CHECK (ballots_counted >= 0),
    failure_reason TEXT,
    -- The signed `BallotBoxSealed` or `BallotBoxSealFailed` message, as the board stores it.
    signed_message BYTEA NOT NULL,
    log_delivery_id TEXT NOT NULL CHECK (log_delivery_id <> ''),
    log_uid UUID NOT NULL,
    log_leaf_index BIGINT NOT NULL CHECK (log_leaf_index >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (election_event_id, election_id, area_id),
    CHECK (CASE status
        WHEN 'sealed' THEN seal_hash IS NOT NULL AND manifest IS NOT NULL
            AND ballots_in_box IS NOT NULL AND ballots_counted IS NOT NULL
            AND failure_reason IS NULL
        ELSE failure_reason IS NOT NULL AND seal_hash IS NULL AND manifest IS NULL
            AND ballots_in_box IS NULL AND ballots_counted IS NULL
    END)
);
CREATE OR REPLACE FUNCTION ballot_box_seal_permanence() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'ballot_box_seal_permanent'
        USING ERRCODE = '42501',
              DETAIL = 'Ballot box seals can''t be changed, deleted or truncated.';
END;
$$;
-- The advisory-lock key of a ballot box's seal. Appends of the box's ballots and
-- their status records take it shared, the sealer exclusively.
CREATE OR REPLACE FUNCTION ballot_box_seal_lock_key(event UUID, election UUID, area UUID)
RETURNS TEXT LANGUAGE sql IMMUTABLE AS $$
    SELECT 'ballot-box-seal:' || event::text || ':' || election::text || ':' || area::text;
$$;
-- Wait for a seal of the box in progress, then refuse the write if the box has a seal.
-- Under READ COMMITTED the check reads a snapshot taken after the wait.
CREATE OR REPLACE FUNCTION ballot_box_seal_check(event UUID, election UUID, area UUID)
RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(
        hashtextextended(ballot_box_seal_lock_key(event, election, area), 0));
    IF EXISTS (
        SELECT 1 FROM ballot_box_seal
        WHERE election_event_id = event AND election_id = election AND area_id = area
    ) THEN
        RAISE EXCEPTION 'ballot_box_sealed'
            USING ERRCODE = '42501',
                  DETAIL = format('The ballot box of election %s, area %s is sealed.',
                                  election, area);
    END IF;
END;
$$;
-- A sealed box's ballots can't change: no record of a ballot board that has a ballot
-- status, a cast vote or a status change, is inserted, updated or deleted in a sealed
-- box, whatever writes it. Statement triggers, so that a batch of votes is checked
-- once: the first statement waits for the boxes' seals in progress, in key order;
-- the second, with a snapshot taken after the wait, reads their seals.
CREATE OR REPLACE FUNCTION ballot_box_records_seal_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    events UUID[] := '{}';
    elections UUID[] := '{}';
    areas UUID[] := '{}';
    more RECORD;
    sealed RECORD;
BEGIN
    IF TG_OP IN ('INSERT', 'UPDATE') THEN
        SELECT COALESCE(array_agg(b.election_event_id), '{}'),
               COALESCE(array_agg(r.election_id::uuid), '{}'),
               COALESCE(array_agg(r.area_id::uuid), '{}')
        INTO events, elections, areas
        FROM new_rows r JOIN ballot_box_board b ON b.board_name = r.board_name
        WHERE r.ballot_status IS NOT NULL;
    END IF;
    IF TG_OP IN ('DELETE', 'UPDATE') THEN
        SELECT COALESCE(array_agg(b.election_event_id), '{}') AS events,
               COALESCE(array_agg(r.election_id::uuid), '{}') AS elections,
               COALESCE(array_agg(r.area_id::uuid), '{}') AS areas
        INTO more
        FROM old_rows r JOIN ballot_box_board b ON b.board_name = r.board_name
        WHERE r.ballot_status IS NOT NULL;
        events := events || more.events;
        elections := elections || more.elections;
        areas := areas || more.areas;
    END IF;
    IF cardinality(events) = 0 THEN
        RETURN NULL;
    END IF;
    IF current_setting('transaction_isolation') <> 'read committed' THEN
        RAISE EXCEPTION 'ballot_box_seal_requires_read_committed'
            USING ERRCODE = '42501',
                  DETAIL = format('Ballot box writes must run at READ COMMITTED, not %s.',
                                  current_setting('transaction_isolation'));
    END IF;
    PERFORM pg_advisory_xact_lock_shared(k) FROM (
        SELECT DISTINCT hashtextextended(ballot_box_seal_lock_key(e, l, a), 0) AS k
        FROM UNNEST(events, elections, areas) AS u(e, l, a) ORDER BY 1
    ) ordered;
    SELECT s.election_id, s.area_id INTO sealed
    FROM UNNEST(events, elections, areas) AS u(e, l, a)
    JOIN ballot_box_seal s ON s.election_event_id = u.e AND s.election_id = u.l
        AND s.area_id = u.a
    LIMIT 1;
    IF FOUND THEN
        RAISE EXCEPTION 'ballot_box_sealed'
            USING ERRCODE = '42501',
                  DETAIL = format('The ballot box of election %s, area %s is sealed.',
                                  sealed.election_id, sealed.area_id);
    END IF;
    RETURN NULL;
END;
$$;
-- TRUNCATE skips the statement triggers above: refused while any box is sealed.
CREATE OR REPLACE FUNCTION ballot_box_records_seal_guard_truncate() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM ballot_box_seal) THEN
        RAISE EXCEPTION 'ballot_box_sealed'
            USING ERRCODE = '42501',
                  DETAIL = format('%s holds sealed ballot boxes and can''t be truncated.',
                                  TG_TABLE_NAME);
    END IF;
    RETURN NULL;
END;
$$;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'ballot_box_seal'::regclass
                   AND tgname = 'ballot_box_seal_permanence') THEN
        CREATE TRIGGER ballot_box_seal_permanence BEFORE UPDATE OR DELETE ON ballot_box_seal
            FOR EACH ROW EXECUTE FUNCTION ballot_box_seal_permanence();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'ballot_box_seal'::regclass
                   AND tgname = 'ballot_box_seal_permanence_truncate') THEN
        CREATE TRIGGER ballot_box_seal_permanence_truncate BEFORE TRUNCATE ON ballot_box_seal
            FOR EACH STATEMENT EXECUTE FUNCTION ballot_box_seal_permanence();
    END IF;
    -- Each trigger is created once, and again if it runs another function: older
    -- releases had a row-level ballot_box_seal_guard() of their own.
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'electoral_log_messages'::regclass
                   AND tgname = 'ballot_box_seal_guard_insert'
                   AND tgfoid = 'ballot_box_records_seal_guard()'::regprocedure) THEN
        DROP TRIGGER IF EXISTS ballot_box_seal_guard_insert ON electoral_log_messages;
        CREATE TRIGGER ballot_box_seal_guard_insert AFTER INSERT ON electoral_log_messages
            REFERENCING NEW TABLE AS new_rows
            FOR EACH STATEMENT EXECUTE FUNCTION ballot_box_records_seal_guard();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'electoral_log_messages'::regclass
                   AND tgname = 'ballot_box_seal_guard_update'
                   AND tgfoid = 'ballot_box_records_seal_guard()'::regprocedure) THEN
        DROP TRIGGER IF EXISTS ballot_box_seal_guard_update ON electoral_log_messages;
        CREATE TRIGGER ballot_box_seal_guard_update AFTER UPDATE ON electoral_log_messages
            REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows
            FOR EACH STATEMENT EXECUTE FUNCTION ballot_box_records_seal_guard();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'electoral_log_messages'::regclass
                   AND tgname = 'ballot_box_seal_guard_delete'
                   AND tgfoid = 'ballot_box_records_seal_guard()'::regprocedure) THEN
        DROP TRIGGER IF EXISTS ballot_box_seal_guard_delete ON electoral_log_messages;
        CREATE TRIGGER ballot_box_seal_guard_delete AFTER DELETE ON electoral_log_messages
            REFERENCING OLD TABLE AS old_rows
            FOR EACH STATEMENT EXECUTE FUNCTION ballot_box_records_seal_guard();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'electoral_log_messages'::regclass
                   AND tgname = 'ballot_box_seal_guard_truncate'
                   AND tgfoid = 'ballot_box_records_seal_guard_truncate()'::regprocedure) THEN
        DROP TRIGGER IF EXISTS ballot_box_seal_guard_truncate ON electoral_log_messages;
        CREATE TRIGGER ballot_box_seal_guard_truncate BEFORE TRUNCATE ON electoral_log_messages
            FOR EACH STATEMENT EXECUTE FUNCTION ballot_box_records_seal_guard_truncate();
    END IF;
END;
$$;

-- Privacy data deliberately lives outside public: console readers are granted
-- all public tables, including future ones, but must never resolve identities.
CREATE SCHEMA IF NOT EXISTS sequent_backend;
REVOKE ALL ON SCHEMA sequent_backend FROM PUBLIC;
CREATE TABLE IF NOT EXISTS sequent_backend.ballot_identity (
    election_event_id UUID PRIMARY KEY,
    mode TEXT NOT NULL CHECK (mode IN ('voter-id', 'pseudonym')),
    mapping_purged_at TIMESTAMPTZ
);
CREATE TABLE IF NOT EXISTS sequent_backend.ballot_code (
    election_event_id UUID NOT NULL,
    code TEXT NOT NULL CHECK (code ~ '^[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}$'),
    kind TEXT NOT NULL CHECK (kind IN ('pseudonym', 'ballot')),
    PRIMARY KEY (election_event_id, code)
);
CREATE TABLE IF NOT EXISTS sequent_backend.voter_pseudonym (
    election_event_id UUID NOT NULL REFERENCES sequent_backend.ballot_identity,
    voter_id TEXT NOT NULL CHECK (voter_id <> ''),
    pseudonym TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (election_event_id, voter_id),
    UNIQUE (election_event_id, pseudonym),
    FOREIGN KEY (election_event_id, pseudonym)
        REFERENCES sequent_backend.ballot_code (election_event_id, code)
);
CREATE TABLE IF NOT EXISTS sequent_backend.voter_participation (
    election_event_id UUID NOT NULL,
    election_id UUID NOT NULL,
    pseudonym TEXT NOT NULL,
    PRIMARY KEY (election_event_id, election_id, pseudonym),
    FOREIGN KEY (election_event_id, pseudonym)
        REFERENCES sequent_backend.voter_pseudonym (election_event_id, pseudonym) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS voter_participation_pseudonym
    ON sequent_backend.voter_participation (election_event_id, pseudonym, election_id);
CREATE TABLE IF NOT EXISTS sequent_backend.ballot_evidence_pending (
    id BIGSERIAL PRIMARY KEY,
    election_event_id UUID NOT NULL,
    received_id UUID NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('received', 'audited')),
    UNIQUE (election_event_id, received_id, kind)
);
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                   WHERE table_schema = 'sequent_backend' AND table_name = 'ballot_evidence_pending'
                     AND column_name = 'created_at') THEN
        ALTER TABLE sequent_backend.ballot_evidence_pending
            ADD COLUMN IF NOT EXISTS created_at TIMESTAMPTZ NOT NULL DEFAULT now();
    END IF;
END;
$$;
CREATE INDEX IF NOT EXISTS ballot_evidence_pending_event
    ON sequent_backend.ballot_evidence_pending (election_event_id, id);
CREATE TABLE IF NOT EXISTS sequent_backend.privacy_message_pending (
    id BIGSERIAL PRIMARY KEY,
    election_event_id UUID NOT NULL,
    delivery_id TEXT NOT NULL,
    message BYTEA NOT NULL,
    UNIQUE (election_event_id, delivery_id)
);
CREATE INDEX IF NOT EXISTS privacy_message_pending_event
    ON sequent_backend.privacy_message_pending (election_event_id, id);
CREATE TABLE IF NOT EXISTS sequent_backend.forensic_network_record (
    id BIGSERIAL PRIMARY KEY,
    election_event_id UUID NOT NULL,
    election_id UUID,
    area_id UUID,
    event_kind TEXT NOT NULL,
    delivery_id TEXT NOT NULL,
    pseudonym TEXT NOT NULL,
    ballot_id TEXT,
    ip TEXT NOT NULL,
    country TEXT,
    user_agent TEXT,
    recorded_at TIMESTAMPTZ NOT NULL,
    UNIQUE (election_event_id, delivery_id)
);
CREATE TABLE IF NOT EXISTS sequent_backend.forensic_summary_pending (
    record_id BIGINT PRIMARY KEY REFERENCES sequent_backend.forensic_network_record(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS forensic_network_address
    ON sequent_backend.forensic_network_record (election_event_id, ip, recorded_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS forensic_network_retention
    ON sequent_backend.forensic_network_record (election_event_id, recorded_at, id);
CREATE TABLE IF NOT EXISTS sequent_backend.forensic_network_summary (
    election_event_id UUID NOT NULL,
    election_id UUID NOT NULL,
    area_id UUID NOT NULL,
    ip TEXT NOT NULL,
    records BIGINT NOT NULL,
    country TEXT,
    first_at TIMESTAMPTZ NOT NULL,
    last_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (election_event_id, election_id, area_id, ip)
);

CREATE TABLE IF NOT EXISTS sequent_backend.forensic_network_pseudonym (
    election_event_id UUID NOT NULL,
    election_id UUID NOT NULL,
    area_id UUID NOT NULL,
    ip TEXT NOT NULL,
    pseudonym TEXT NOT NULL,
    records BIGINT NOT NULL,
    PRIMARY KEY (election_event_id, election_id, area_id, ip, pseudonym)
);
-- Event-wide address previews must not scan every election/area's pseudonyms.
CREATE INDEX IF NOT EXISTS forensic_pseudonym_address
    ON sequent_backend.forensic_network_pseudonym (election_event_id, ip, pseudonym, election_id);
CREATE INDEX IF NOT EXISTS forensic_summary_address
    ON sequent_backend.forensic_network_summary (election_event_id, ip, election_id);
-- A shared per-session limiter; only an irreversible digest is retained.
CREATE TABLE IF NOT EXISTS sequent_backend.ballot_log_search_limit (
    session_key BYTEA PRIMARY KEY CHECK (octet_length(session_key) = 32),
    searched_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS ballot_log_search_expiry
    ON sequent_backend.ballot_log_search_limit (searched_at);
CREATE INDEX IF NOT EXISTS electoral_log_ballot_page ON electoral_log_messages
    (board_name, (area_id::uuid), id DESC)
    WHERE ballot_content IS NOT NULL;
CREATE INDEX IF NOT EXISTS electoral_log_ballot_pseudonym ON electoral_log_messages
    (board_name, (area_id::uuid), user_id text_pattern_ops, id DESC)
    WHERE ballot_content IS NOT NULL;
CREATE INDEX IF NOT EXISTS ballot_box_privacy_received_code
    ON ballot_box_received (election_event_id, area_id, ballot_id text_pattern_ops) WHERE status = 'cast';
CREATE INDEX IF NOT EXISTS ballot_box_received_hash
    ON ballot_box_received (election_event_id, ballot_hash);

CREATE OR REPLACE FUNCTION sequent_backend.immutable_ballot_identity() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR NEW.mode <> OLD.mode
       OR (OLD.mapping_purged_at IS NOT NULL AND NEW.mapping_purged_at IS DISTINCT FROM OLD.mapping_purged_at) THEN
        RAISE EXCEPTION 'ballot_identity_immutable' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE FUNCTION sequent_backend.guard_private_ballot() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE privacy BOOLEAN;
BEGIN
    SELECT mode = 'pseudonym' INTO privacy FROM sequent_backend.ballot_identity
        WHERE election_event_id = NEW.election_event_id;
    IF NOT COALESCE(privacy, false) THEN RETURN NEW; END IF;
    IF NOT EXISTS (SELECT 1 FROM sequent_backend.voter_pseudonym
                   WHERE election_event_id = NEW.election_event_id AND pseudonym = NEW.voter_id) THEN
        RAISE EXCEPTION 'ballot_pseudonym_not_allocated' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END;
$$;
-- Refuse a vote of a pseudonymous event whose voter is not an allocated pseudonym,
-- or that carries network data or a username of its own. Pseudonyms and an event's
-- identity mode never change once set, so the check holds when the vote commits.
CREATE OR REPLACE FUNCTION sequent_backend.check_private_ballot(
    event UUID, voter TEXT, username TEXT, network BOOLEAN) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM sequent_backend.ballot_identity
                   WHERE election_event_id = event AND mode = 'pseudonym') THEN
        RETURN;
    END IF;
    IF network OR (username IS NOT NULL AND username <> voter) THEN
        RAISE EXCEPTION 'ballot_private_fields_forbidden' USING ERRCODE = '42501';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM sequent_backend.voter_pseudonym
                   WHERE election_event_id = event AND pseudonym = voter) THEN
        RAISE EXCEPTION 'ballot_pseudonym_not_allocated' USING ERRCODE = '42501';
    END IF;
END;
$$;
CREATE OR REPLACE FUNCTION sequent_backend.queue_received_evidence() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE entry_kind TEXT;
BEGIN
    IF TG_OP = 'INSERT' THEN entry_kind := 'received';
    ELSIF NEW.status = 'audited' AND OLD.status <> 'audited' THEN entry_kind := 'audited';
    ELSE RETURN NEW;
    END IF;
    INSERT INTO sequent_backend.ballot_evidence_pending (election_event_id, received_id, kind)
        SELECT NEW.election_event_id, NEW.id, entry_kind
        FROM sequent_backend.ballot_identity
        WHERE election_event_id = NEW.election_event_id AND mode = 'pseudonym'
        ON CONFLICT DO NOTHING;
    RETURN NEW;
END;
$$;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'sequent_backend.ballot_identity'::regclass
                   AND tgname = 'ballot_identity_immutable') THEN
        CREATE TRIGGER ballot_identity_immutable BEFORE UPDATE OR DELETE ON sequent_backend.ballot_identity
            FOR EACH ROW EXECUTE FUNCTION sequent_backend.immutable_ballot_identity();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgrelid = 'ballot_box_received'::regclass
                   AND tgname = 'received_privacy_guard') THEN
        CREATE TRIGGER received_privacy_guard BEFORE INSERT OR UPDATE ON ballot_box_received
            FOR EACH ROW EXECUTE FUNCTION sequent_backend.guard_private_ballot();
        CREATE TRIGGER received_privacy_evidence AFTER INSERT OR UPDATE ON ballot_box_received
            FOR EACH ROW EXECUTE FUNCTION sequent_backend.queue_received_evidence();
    END IF;
END;
$$;


-- Non-identifying evidence survives deletion of the private identities/records.
CREATE TABLE IF NOT EXISTS sequent_backend.privacy_purge_evidence (
    id BIGSERIAL PRIMARY KEY,
    election_event_id UUID NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('mappings', 'network')),
    cutoff TIMESTAMPTZ,
    removed BIGINT NOT NULL CHECK (removed >= 0),
    completed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS sequent_backend.private_receipt_document (
    election_event_id UUID NOT NULL,
    document_id UUID NOT NULL,
    pseudonym TEXT NOT NULL,
    PRIMARY KEY (election_event_id, document_id)
);

COMMIT;
