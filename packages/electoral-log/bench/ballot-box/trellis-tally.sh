#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only

# trellis-tally.sh <out dir> <table|trellis|trellis2> <accept seconds>: fill a fresh database
# with votes, then time the tally reads of its ballot table or of its Trellis boards
# (meta#15967). Run from the repository root with SCHEMA=packages/electoral-log/schema.sql
# and TOOL set to the built ballot_box_load example.
set -euo pipefail
OUT="$1"; MODE="$2"; SECS="$3"; mkdir -p "$OUT"
IMAGE="${IMAGE:-postgres:18}"; PG_CPUS="${PG_CPUS:-8-11}"; TOOL_CPUS="${TOOL_CPUS:-12-15}"; PORT="${PORT:-55442}"
SCHEMA="${SCHEMA:?}"; TOOL="${TOOL:?}"
C=trellis-bench-db
docker rm -fv "$C" >/dev/null 2>&1 || true
trap 'docker rm -fv "$C" >/dev/null 2>&1 || true' EXIT
docker run -d --name "$C" --cpuset-cpus "$PG_CPUS" --memory 6g --shm-size 1g \
    -p "127.0.0.1:$PORT:5432" -e POSTGRES_PASSWORD=bench -e POSTGRES_DB=ballot_box "$IMAGE" \
    postgres -c shared_buffers=1536MB -c effective_cache_size=4GB -c work_mem=32MB \
    -c maintenance_work_mem=512MB -c max_wal_size=8GB -c random_page_cost=1.1 \
    -c effective_io_concurrency=200 -c synchronous_commit=on -c max_connections=200 \
    -c wal_compression=lz4 >/dev/null
until docker exec "$C" pg_isready -U postgres -d ballot_box >/dev/null 2>&1; do sleep 1; done
sleep 2
psql() { docker exec -i "$C" psql -U postgres -d ballot_box -q -v ON_ERROR_STOP=1 "$@"; }
psql < "$SCHEMA" >/dev/null 2>&1
export ELECTORAL_LOG_PG_HOST=127.0.0.1 ELECTORAL_LOG_PG_PORT="$PORT" ELECTORAL_LOG_PG_USER=postgres \
    ELECTORAL_LOG_PG_PASSWORD=bench ELECTORAL_LOG_PG_DATABASE=ballot_box ELECTORAL_LOG_PG_SSLMODE=disable
t() { taskset -c "$TOOL_CPUS" "$TOOL" "$@"; }
if [[ $MODE == table ]]; then
    t accept --seconds "$SECS" --clients 32 > "$OUT/fill.log" 2>&1
    event=$(grep -o '^event [0-9a-f-]*' "$OUT/fill.log" | cut -d' ' -f2)
    # The tally reads only sequenced ballots: count them all as sequenced.
    psql -c "TRUNCATE ballot_box_pending" -c "VACUUM ANALYZE ballot_box_ballot" -c "VACUUM ANALYZE ballot_box_voter" -c CHECKPOINT
else
    t trellis-accept --seconds "$SECS" --clients 2000 --boards 4 > "$OUT/fill.log" 2>&1
    event=$(grep -oE 'event [0-9a-f-]{36}' "$OUT/fill.log" | head -1 | cut -d' ' -f2)
    pk=$(grep '^system key' "$OUT/fill.log" | cut -d' ' -f3)
    psql -c "VACUUM ANALYZE electoral_log_messages" -c "VACUUM ANALYZE trellis_leaves" -c "VACUUM ANALYZE ballot_box_voter" -c CHECKPOINT
fi
grep '^summary' "$OUT/fill.log" | sed 's/^/fill /'
psql -At -c "SELECT 'database ' || pg_size_pretty(pg_database_size('ballot_box'))"
run() { local name=$1; shift; t tally-reads --event "$event" "$@" > "$OUT/$name.log" 2>&1 || { echo "$name failed"; tail -3 "$OUT/$name.log"; return; }; echo "$name | $(grep -E '^(summary|tally index)' "$OUT/$name.log" | tr '\n' ' ')"; }
if [[ $MODE == table ]]; then
    run table-1el-cold; run table-1el-warm; run table-all --elections 0
elif [[ $MODE == trellis2 ]]; then
    run trellis-all-index-cold --trellis --elections 0 --area-index
    run trellis-all-index-warm --trellis --elections 0
    run trellis-all-index-checks-p8 --trellis --elections 0 --parallel 8 --system-pk "$pk" --check-leaves
else
    run trellis-1el-cold --trellis; run trellis-1el-warm --trellis
    run trellis-1el-sigs --trellis --system-pk "$pk"
    run trellis-1el-sigs-leaves --trellis --system-pk "$pk" --check-leaves
    run trellis-1el-index --trellis --area-index
    run trellis-1el-index-sigs-leaves --trellis --area-index --system-pk "$pk" --check-leaves
    run trellis-all-index-sigs-leaves --trellis --elections 0 --system-pk "$pk" --check-leaves
    psql -At -c "SELECT 'messages ' || pg_size_pretty(pg_total_relation_size('electoral_log_messages')) || ', leaves ' || pg_size_pretty(pg_total_relation_size('trellis_leaves'))"
fi
