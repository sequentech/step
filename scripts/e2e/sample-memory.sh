#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Sample the memory of a Compose stack's services for the plurality lane's benchmarks.
#
#   scripts/e2e/sample-memory.sh OUTPUT INTERVAL SERVICE=CONTAINER...
#
# Appends one line per service every INTERVAL seconds to OUTPUT, until killed:
#
#   <unix ms>\t<service>\t<working set bytes>\t<limit bytes, 0 for none>\t<OOM kills so far>
#
# The working set is the container's cgroup v2 memory.current less its inactive file
# cache (memory.stat inactive_file), as docker stats shows it: the cache the kernel
# reclaims before any OOM kill does not count. memory.peak is not used: it counts that
# cache, and before Linux 6.12 it cannot be reset, so it cannot cover one case. OOM kills
# are memory.events oom_kill, plus one each time the container's main process was
# OOM-killed (docker inspect .State.OOMKilled) and the container restarted. Without
# cgroup v2 files the sample comes from docker stats.
#
# The driver, which has no Docker access, reads the samples of each benchmark case's
# own window from OUTPUT (benchmarks/memory.tsv in the lane's results).
set -uo pipefail

DOCKER=${DOCKER:-docker}
output=${1:?OUTPUT is required}
interval=${2:?INTERVAL is required}
shift 2
# Parallel arrays, one entry per service (Bash 3.2 has no associative arrays).
services=() containers=() cgroups=() kills_before=() last_kills=()
for pair in "$@"; do
    services+=("${pair%%=*}")
    containers+=("${pair#*=}")
    cgroups+=('')
    kills_before+=(0)
    last_kills+=(0)
done
mkdir -p -- "$(dirname -- "$output")"

# The cgroup directory of service i's main process, or nothing.
resolve() {
    local i=$1 pid path
    cgroups[i]=''
    pid=$($DOCKER inspect --format '{{.State.Pid}}' "${containers[i]}" 2> /dev/null) || return 0
    [[ $pid =~ ^[1-9][0-9]*$ ]] || return 0
    path=$(sed -n 's/^0:://p' "/proc/$pid/cgroup" 2> /dev/null)
    if [[ -n $path && -r /sys/fs/cgroup$path/memory.current ]]; then
        cgroups[i]=/sys/fs/cgroup$path
    fi
}

# Bytes in docker stats' notation (e.g. 1.5GiB, 300MiB, 12kB).
bytes_of() {
    awk -v value="$1" 'BEGIN {
        n = value + 0; unit = value; sub(/^[0-9.]+/, "", unit)
        m["B"] = 1; m["kB"] = 1e3; m["KiB"] = 1024; m["MB"] = 1e6; m["MiB"] = 1048576
        m["GB"] = 1e9; m["GiB"] = 1073741824; m["TB"] = 1e12; m["TiB"] = 1099511627776
        printf "%.0f\n", n * (unit in m ? m[unit] : 1)
    }'
}

# The value of NAME in a cgroup key-value file.
field() {
    local file=$1 wanted=$2 name value
    while read -r name value; do
        if [[ $name == "$wanted" ]]; then echo "$value"; return 0; fi
    done < "$file"
    echo 0
}

# Unix time in milliseconds: Bash 5's clock, else date's seconds.
now_ms() {
    local real=${EPOCHREALTIME:-}
    if [[ $real == *.* ]]; then
        local fraction=${real#*.}000
        echo "${real%.*}${fraction:0:3}"
    else
        echo "$(date +%s)000"
    fi
}

for i in "${!services[@]}"; do resolve "$i"; done

while true; do
    now=$(now_ms)
    for i in "${!services[@]}"; do
        dir=${cgroups[i]}
        if [[ -z $dir || ! -r $dir/memory.current ]]; then
            # The container restarted or stopped: its old cgroup's kills carry over, and an
            # OOM-killed main process counts once.
            if [[ -n $dir ]]; then
                kills_before[i]=$((kills_before[i] + last_kills[i]))
                last_kills[i]=0
                if [[ $($DOCKER inspect --format '{{.State.OOMKilled}}' "${containers[i]}" 2> /dev/null) == true ]]; then
                    kills_before[i]=$((kills_before[i] + 1))
                fi
            fi
            resolve "$i"
            dir=${cgroups[i]}
        fi
        if [[ -n $dir ]]; then
            current=$(< "$dir/memory.current") || continue
            inactive=$(field "$dir/memory.stat" inactive_file)
            limit=$(< "$dir/memory.max")
            [[ $limit == max ]] && limit=0
            kills=$(field "$dir/memory.events" oom_kill)
            last_kills[i]=$kills
            working=$((current > inactive ? current - inactive : 0))
        else
            read -r usage _ total < <($DOCKER stats --no-stream --format '{{.MemUsage}}' \
                "${containers[i]}" 2> /dev/null) || continue
            [[ -n ${usage:-} ]] || continue
            working=$(bytes_of "$usage")
            limit=$(bytes_of "$total")
            kills=0
        fi
        printf '%s\t%s\t%s\t%s\t%s\n' "$now" "${services[i]}" "$working" "$limit" \
            "$((kills + kills_before[i]))" >> "$output"
    done
    sleep "$interval"
done
