#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# limit.sh <out dir> [seconds per step] [steps]: the votes per second the ballot box
# takes, now that a cast vote is only a record on its event's Trellis ballot boards
# (meta#15967). It starts its own PostgreSQL, pinned to PG_CPUS, applies the schema,
# accepts votes through `PostgresStore::accept_ballot` at more and more concurrent
# clients, step after step, and reports each step's throughput and latency, and the
# most votes per second taken with p99 within P99_MS. Then it times the tally's reads
# of the votes it stored, plain and with each record verified. It removes the
# container, with its data, at the end.
#
# Run from the repository root, with the tool built:
#   cargo build --release --target-dir packages/rust-local-target \
#       -p electoral-log --example ballot_box_load
#   TOOL=packages/rust-local-target/release/examples/ballot_box_load \
#       packages/electoral-log/bench/ballot-box/limit.sh /tmp/limit 60
set -euo pipefail
OUT="$1"; SECS="${2:-60}"; STEPS="${3:-16,64,256,512,1024,2048}"; mkdir -p "$OUT"
IMAGE="${IMAGE:-postgres:18}"; PG_CPUS="${PG_CPUS:-8-11}"; TOOL_CPUS="${TOOL_CPUS:-12-15}"
PORT="${PORT:-55443}"; P99_MS="${P99_MS:-2000}"; BYTES="${BYTES:-2048}"
SCHEMA="${SCHEMA:-packages/electoral-log/schema.sql}"; TOOL="${TOOL:?TOOL names the built ballot_box_load}"
C=ballot-box-limit
docker rm -fv "$C" >/dev/null 2>&1 || true
trap 'docker rm -fv "$C" >/dev/null 2>&1 || true' EXIT
docker run -d --name "$C" --cpuset-cpus "$PG_CPUS" --memory 6g --shm-size 1g \
    -p "127.0.0.1:$PORT:5432" -e POSTGRES_PASSWORD=bench -e POSTGRES_DB=ballot_box "$IMAGE" \
    postgres -c shared_buffers=1536MB -c effective_cache_size=4GB -c work_mem=32MB \
    -c maintenance_work_mem=512MB -c max_wal_size=8GB -c random_page_cost=1.1 \
    -c effective_io_concurrency=200 -c synchronous_commit=on -c max_connections=300 \
    -c wal_compression=lz4 >/dev/null
until docker exec "$C" pg_isready -U postgres -d ballot_box >/dev/null 2>&1; do sleep 1; done
sleep 2
psql() { docker exec -i "$C" psql -U postgres -d ballot_box -q -v ON_ERROR_STOP=1 "$@"; }
psql < "$SCHEMA" >/dev/null
export ELECTORAL_LOG_PG_HOST=127.0.0.1 ELECTORAL_LOG_PG_PORT="$PORT" ELECTORAL_LOG_PG_USER=postgres \
    ELECTORAL_LOG_PG_PASSWORD=bench ELECTORAL_LOG_PG_DATABASE=ballot_box ELECTORAL_LOG_PG_SSLMODE=disable
t() { taskset -c "$TOOL_CPUS" "$TOOL" "$@"; }

t limit --seconds "$SECS" --steps "$STEPS" --p99-ms "$P99_MS" --bytes "$BYTES" \
    --report-every 15 | tee "$OUT/limit.log"
event=$(grep -oE '^event [0-9a-f-]{36}' "$OUT/limit.log" | head -1 | cut -d' ' -f2)
pk=$(grep '^system key' "$OUT/limit.log" | head -1 | cut -d' ' -f3)
psql -c "VACUUM ANALYZE electoral_log_messages" -c "VACUUM ANALYZE trellis_leaves" \
    -c "VACUUM ANALYZE ballot_box_voter" -c CHECKPOINT
psql -At -c "SELECT 'database ' || pg_size_pretty(pg_database_size('ballot_box')) \
    || ', records ' || pg_size_pretty(pg_total_relation_size('electoral_log_messages')) \
    || ', leaves ' || pg_size_pretty(pg_total_relation_size('trellis_leaves'))" | tee "$OUT/size.log"
run() {
    local name=$1; shift
    t tally-reads --event "$event" "$@" > "$OUT/$name.log" 2>&1 \
        || { echo "$name failed"; tail -3 "$OUT/$name.log"; return; }
    echo "$name | $(grep '^summary' "$OUT/$name.log")"
}
run tally-1-election
run tally-all-elections --elections 0 --parallel 4
run tally-all-verified --elections 0 --parallel 4 --verify "$pk"
