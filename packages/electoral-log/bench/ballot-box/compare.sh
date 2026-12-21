#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# Compares the ballot box's throughput under two builds: votes accepted per second
# through `PostgresStore::accept_ballot`, then the sequencer's appends of those
# ballots' records to the event's board, per second. Each run gets a new PostgreSQL
# container, tuned as run.sh's and pinned to its own CPUs, with the variant's
# schema; runs of the variants alternate, so that the host's other work weighs on
# both alike. Runs on the host, without the development stack:
#
#   packages/electoral-log/bench/ballot-box/compare.sh OUT_DIR ROUNDS SECONDS \
#       NAME=LOAD_TOOL:SCHEMA_SQL NAME=LOAD_TOOL:SCHEMA_SQL ...
#
# LOAD_TOOL is a release build of the `ballot_box_load` example. Results go to
# OUT_DIR/results.tsv, one line per run. PG_CPUS and TOOL_CPUS pick the CPUs.
set -euo pipefail

OUT="$1"
ROUNDS="$2"
SECONDS_PER_RUN="$3"
shift 3
VARIANTS=("$@")
IMAGE="${IMAGE:-sequentech.local/postgresql:latest}"
PG_CPUS="${PG_CPUS:-8-11}"
TOOL_CPUS="${TOOL_CPUS:-12-15}"
CLIENTS="${CLIENTS:-32}"
BYTES="${BYTES:-2048}"
PORT="${PORT:-55432}"
CONTAINER=elog-ballot-box-compare
mkdir -p "$OUT"
RESULTS="$OUT/results.tsv"
[[ -f "$RESULTS" ]] || printf 'variant\tround\tclients\tbytes\tvotes_per_s\taccept_line\tsequenced_per_s\tsequence_line\n' > "$RESULTS"

cleanup() { docker rm -fv "$CONTAINER" >/dev/null 2>&1 || true; }
trap cleanup EXIT

run_one() { # name tool schema round
    local name="$1" tool="$2" schema="$3" round="$4" log="$OUT/$1-$4.log"
    cleanup
    docker run -d --name "$CONTAINER" --cpuset-cpus "$PG_CPUS" --memory 6g --shm-size 1g \
        -p "127.0.0.1:$PORT:5432" -e POSTGRES_PASSWORD=bench -e POSTGRES_DB=ballot_box "$IMAGE" \
        postgres -c shared_buffers=1536MB -c effective_cache_size=4GB -c work_mem=32MB \
        -c maintenance_work_mem=512MB -c max_wal_size=8GB -c random_page_cost=1.1 \
        -c effective_io_concurrency=200 -c synchronous_commit=on -c max_connections=200 \
        -c wal_compression=lz4 >/dev/null
    until docker exec "$CONTAINER" pg_isready -U postgres -d ballot_box >/dev/null 2>&1; do sleep 1; done
    sleep 2
    docker exec -i "$CONTAINER" psql -U postgres -d ballot_box -q -v ON_ERROR_STOP=1 < "$schema" >/dev/null
    export ELECTORAL_LOG_PG_HOST=127.0.0.1 ELECTORAL_LOG_PG_PORT="$PORT" ELECTORAL_LOG_PG_USER=postgres \
        ELECTORAL_LOG_PG_PASSWORD=bench ELECTORAL_LOG_PG_DATABASE=ballot_box ELECTORAL_LOG_PG_SSLMODE=disable
    taskset -c "$TOOL_CPUS" "$tool" accept --seconds "$SECONDS_PER_RUN" --clients "$CLIENTS" \
        --bytes "$BYTES" > "$log" 2>&1
    local event votes accept_line
    event=$(grep -o '^event [0-9a-f-]*' "$log" | cut -d' ' -f2)
    accept_line=$(grep '^summary:' "$log" | head -1 | tr '\t' ' ')
    votes=$(grep -oE '= [0-9]+ votes/s' <<<"$accept_line" | cut -d' ' -f2)
    docker exec "$CONTAINER" psql -U postgres -d ballot_box -q -c "CHECKPOINT;" >/dev/null
    taskset -c "$TOOL_CPUS" "$tool" sequence --event "$event" --seconds "$SECONDS_PER_RUN" \
        >> "$log" 2>&1
    local sequence_line sequenced
    sequence_line=$(grep '^sequenced' "$log" | tail -1 | tr '\t' ' ')
    sequenced=$(grep -oE '= [0-9]+ records/s' <<<"$sequence_line" | cut -d' ' -f2)
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$round" "$CLIENTS" "$BYTES" "${votes:-?}" \
        "$accept_line" "${sequenced:-?}" "$sequence_line" >> "$RESULTS"
    echo "$name round $round: ${votes:-?} votes/s, ${sequenced:-?} records/s"
}

for round in $(seq 1 "$ROUNDS"); do
    for variant in "${VARIANTS[@]}"; do
        name="${variant%%=*}"
        rest="${variant#*=}"
        run_one "$name" "${rest%%:*}" "${rest#*:}" "$round"
    done
done
