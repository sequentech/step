#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# limit.sh <out dir> [seconds per step] [steps] [sustained seconds]: the votes per
# second the ballot box takes, now that a cast vote is only a record on its event's
# Trellis ballot boards (meta#15967). Each step starts a fresh PostgreSQL, pinned to
# PG_CPUS, applies the schema and accepts votes through
# `PostgresStore::accept_ballot` from that many concurrent clients; the table gives
# each step's throughput and latency, and the limit is the most votes per second
# taken with p99 within P99_MS. A last, longer run at the limit's clients shows how
# the rate holds as the event grows, and then the tally's reads of what it stored
# are timed, plain and with every record verified. The container and its data are
# removed at the end.
#
# Run from the repository root, with the tool built:
#   cargo build --release --target-dir packages/rust-local-target \
#       -p electoral-log --example ballot_box_load
#   TOOL=packages/rust-local-target/release/examples/ballot_box_load \
#       packages/electoral-log/bench/ballot-box/limit.sh /tmp/limit 60
# Nothing else should use the host's CPUs meanwhile. PG_MEMORY, SHARED_BUFFERS and
# EFFECTIVE_CACHE size the database (6g, 1536MB and 4GB by default: its indexes
# outgrow that memory after about a million votes, and the rate falls); with
# SUSTAINED_CLIENTS=<n> only the sustained run runs. A run writes about 5.6 KB per
# vote to the disk, plus WAL: mind the free space.
set -euo pipefail
OUT="$1"; SECS="${2:-60}"; STEPS="${3:-16,64,128,256,512,1024,2048}"; SUSTAINED="${4:-600}"
mkdir -p "$OUT"
IMAGE="${IMAGE:-postgres:18}"; PG_CPUS="${PG_CPUS:-8-11}"; TOOL_CPUS="${TOOL_CPUS:-12-15}"
PORT="${PORT:-55443}"; P99_MS="${P99_MS:-2000}"; BYTES="${BYTES:-2048}"
# The database container's memory and shared buffers; SUSTAINED_CLIENTS skips the
# ramp and runs only the sustained step at that many clients.
PG_MEMORY="${PG_MEMORY:-6g}"; SHARED_BUFFERS="${SHARED_BUFFERS:-1536MB}"
EFFECTIVE_CACHE="${EFFECTIVE_CACHE:-4GB}"; SUSTAINED_CLIENTS="${SUSTAINED_CLIENTS:-}"
SCHEMA="${SCHEMA:-packages/electoral-log/schema.sql}"; TOOL="${TOOL:?TOOL names the built ballot_box_load}"
C=ballot-box-limit
trap 'docker rm -fv "$C" >/dev/null 2>&1 || true' EXIT
fresh() {
    docker rm -fv "$C" >/dev/null 2>&1 || true
    docker run -d --name "$C" --cpuset-cpus "$PG_CPUS" --memory "$PG_MEMORY" --shm-size 1g \
        -p "127.0.0.1:$PORT:5432" -e POSTGRES_PASSWORD=bench -e POSTGRES_DB=ballot_box "$IMAGE" \
        postgres -c shared_buffers="$SHARED_BUFFERS" -c effective_cache_size="$EFFECTIVE_CACHE" -c work_mem=32MB \
        -c maintenance_work_mem=512MB -c max_wal_size=8GB -c random_page_cost=1.1 \
        -c effective_io_concurrency=200 -c synchronous_commit=on -c max_connections=300 \
        -c wal_compression=lz4 >/dev/null
    until docker exec "$C" pg_isready -U postgres -d ballot_box >/dev/null 2>&1; do sleep 1; done
    sleep 2
    psql < "$SCHEMA" >/dev/null 2>&1
}
psql() { docker exec -i "$C" psql -U postgres -d ballot_box -q -v ON_ERROR_STOP=1 "$@"; }
export ELECTORAL_LOG_PG_HOST=127.0.0.1 ELECTORAL_LOG_PG_PORT="$PORT" ELECTORAL_LOG_PG_USER=postgres \
    ELECTORAL_LOG_PG_PASSWORD=bench ELECTORAL_LOG_PG_DATABASE=ballot_box ELECTORAL_LOG_PG_SSLMODE=disable
t() { taskset -c "$TOOL_CPUS" "$TOOL" "$@"; }
accept() { t accept --bytes "$BYTES" --report-every 15 "$@"; }

if [[ -n $SUSTAINED_CLIENTS ]]; then
    best_clients=$SUSTAINED_CLIENTS
else
    echo "| clients | votes/s | p50 ms | p95 ms | p99 ms | max ms | errors |" > "$OUT/steps.md"
    echo "|---:|---:|---:|---:|---:|---:|---:|" >> "$OUT/steps.md"
    best=0; best_clients=0
    for clients in ${STEPS//,/ }; do
        fresh
        accept --seconds "$SECS" --clients "$clients" > "$OUT/step-$clients.log" 2>&1
        line=$(grep '^summary' "$OUT/step-$clients.log")
        echo "$clients clients | $line"
        read -r rate p50 p95 p99 max errors < <(sed -E 's/.*= ([0-9]+) votes\/s; latency ms p50 ([0-9.]+) p95 ([0-9.]+) p99 ([0-9.]+) max ([0-9.]+);.*; ([0-9]+) errors/\1 \2 \3 \4 \5 \6/' <<<"$line")
        echo "| $clients | $rate | $p50 | $p95 | $p99 | $max | $errors |" >> "$OUT/steps.md"
        if [[ $errors == 0 ]] && awk -v p="$p99" -v b="$P99_MS" 'BEGIN { exit !(p <= b) }' && (( rate > best )); then
            best=$rate; best_clients=$clients
        fi
    done
    cat "$OUT/steps.md"
    echo "limit: $best votes/s at $best_clients clients, p99 within $P99_MS ms" | tee "$OUT/limit.txt"
    (( best_clients > 0 )) || exit 1
fi
fresh
accept --seconds "$SUSTAINED" --clients "$best_clients" | tee "$OUT/sustained.log"
event=$(grep -oE '^event [0-9a-f-]{36}' "$OUT/sustained.log" | head -1 | cut -d' ' -f2)
pk=$(grep '^system key' "$OUT/sustained.log" | head -1 | cut -d' ' -f3)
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
