#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

# Sample the memory of a Compose stack's services for the plurality lane's benchmarks.
#
#   scripts/e2e/sample-memory.sh OUTPUT INTERVAL SERVICE=CONTAINER... [-- SERVICE=CONTAINER...]
#
# The services before -- are sampled for their memory and CPU; a SERVICE= with no container
# is one the run script requires and found no running container of. The services after --
# (every other container of the stack) are sampled for their CPU alone: the benchmarks wait
# until the whole stack is idle, not only the services whose memory they judge.
#
# First appends a line naming its interval and one line per service naming it and its
# memory limit (docker inspect's HostConfig.Memory, 0 for none), so a reader knows how
# often to expect a sample and which services it should find, then one line per required
# service without a container and one per CPU-only service:
#
#   #\tinterval\t<seconds>
#   #\tservice\t<service>\t<limit bytes, 0 for none>
#   #\tunsampled\t<service>
#   #\tidle\t<service>
#
# then, every INTERVAL seconds until killed or until the process that started it is gone,
# one line per memory service and one per CPU-only service, all of a round with the
# round's time:
#
#   <unix ms>\t<service>\t<working set bytes>\t<limit bytes, 0 for none>\t<OOM kills so far>\t<CPU us>
#   <unix ms>\t<service>\tcpu\t<CPU us>
#
# CPU us is the cgroup's cpu.stat usage_usec, the CPU time its processes used so far, in
# microseconds (- without cgroup v2 files): the benchmarks calibrate the runner only once
# the services have gone idle, which the driver reads from how fast it grows.
#
# The working set is the container's cgroup v2 memory.current less its inactive file
# cache (memory.stat inactive_file), as docker stats shows it: the cache the kernel
# reclaims before any OOM kill does not count. memory.peak is not used: it counts that
# cache, and before Linux 6.12 it cannot be reset, so it cannot cover one case.
#
# OOM kills so far are the larger of two counts. One is the cgroup's memory.events
# oom_kill, summed over the container's lives: a restarted container's cgroup starts
# again from 0, so a count that went down carries the last one over. The other is
# Docker's own oom events for the container (docker events, watched from the start),
# which also see a kill and a restart that both fell between two samples. Without
# cgroup v2 files the working set comes from docker stats, and the limit is still
# HostConfig.Memory: docker stats shows the host's memory for a container without one.
#
# The driver, which has no Docker access, reads the samples of each benchmark case's
# own window from OUTPUT: the run scripts write benchmarks/memory.tsv in the run's results
# directory (STEP_E2E_OUTPUT_DIR), mounted at /out in the driver, beside run.json, not under
# robot/plurality.
#
# The sampler inherits the run script's open files, its project lock among them: each
# round it checks that the process that started it is still its parent, and exits when
# it is not (the run script was killed with SIGKILL and never stopped it), so an orphaned
# sampler never holds the lock.
#
# SAMPLE_MEMORY_PROC and SAMPLE_MEMORY_CGROUP (default /proc and /sys/fs/cgroup), and
# SAMPLE_MEMORY_SELF_PROC (default /proc, where it reads its own parent) are for the
# script's tests.
set -uo pipefail

DOCKER=${DOCKER:-docker}
PROC=${SAMPLE_MEMORY_PROC:-/proc}
CGROUP=${SAMPLE_MEMORY_CGROUP:-/sys/fs/cgroup}
output=${1:?OUTPUT is required}
interval=${2:?INTERVAL is required}
shift 2
# Parallel arrays, one entry per service (Bash 3.2 has no associative arrays); kinds[i] is
# memory or cpu (after --).
services=() containers=() kinds=() cgroups=() limits=() kills_before=() last_kills=()
unsampled=()
kind=memory
for pair in "$@"; do
    if [[ $pair == -- ]]; then kind=cpu; continue; fi
    if [[ -z ${pair#*=} ]]; then
        [[ $kind == memory ]] && unsampled+=("${pair%%=*}")
        continue
    fi
    services+=("${pair%%=*}")
    containers+=("${pair#*=}")
    kinds+=("$kind")
    cgroups+=('')
    limits+=(0)
    kills_before+=(0)
    last_kills+=(0)
done
mkdir -p -- "$(dirname -- "$output")"

# Docker's oom events of the containers, one container ID per line.
events=$(mktemp "${TMPDIR:-/tmp}/sample-memory-events.XXXXXX")
filters=()
for i in ${containers[@]+"${!containers[@]}"}; do
    [[ ${kinds[i]} == memory ]] && filters+=(--filter "container=${containers[i]}")
done
$DOCKER events --filter event=oom ${filters[@]+"${filters[@]}"} --format '{{.Actor.ID}}' \
    >> "$events" 2> /dev/null &
watcher=$!
stop() {
    kill "$watcher" 2> /dev/null
    rm -f -- "$events"
    exit 0
}
trap stop TERM INT

# The process that started the sampler. Each round the sampler checks it is still its parent
# (read from /proc; an orphan's parent is init or a subreaper); without /proc it checks that
# the process still exists (kill -0), which a parent that is a zombie not yet reaped passes.
starter=$PPID
self_proc=${SAMPLE_MEMORY_SELF_PROC:-/proc}
started_by_parent() {
    local stat
    if read -r stat 2> /dev/null < "$self_proc/$$/stat"; then
        stat=${stat##*) }
        # shellcheck disable=SC2086 # the fields after the name: state, then the parent's PID.
        set -- $stat
        [[ $2 == "$starter" ]]
    else
        kill -0 "$starter" 2> /dev/null
    fi
}

# The cgroup directory of service i's main process, or nothing.
resolve() {
    local i=$1 pid path
    cgroups[i]=''
    pid=$($DOCKER inspect --format '{{.State.Pid}}' "${containers[i]}" 2> /dev/null) || return 0
    [[ $pid =~ ^[1-9][0-9]*$ ]] || return 0
    path=$(sed -n 's/^0:://p' "$PROC/$pid/cgroup" 2> /dev/null)
    if [[ -n $path && -r $CGROUP$path/memory.current ]]; then
        cgroups[i]=$CGROUP$path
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

# Docker's oom events of service i so far.
events_of() {
    local count
    count=$(grep -c -- "^${containers[$1]}" "$events" 2> /dev/null) || count=0
    echo "${count:-0}"
}

printf '#\tinterval\t%s\n' "$interval" >> "$output"
for i in ${services[@]+"${!services[@]}"}; do
    [[ ${kinds[i]} == memory ]] || continue
    limit=$($DOCKER inspect --format '{{.HostConfig.Memory}}' "${containers[i]}" 2> /dev/null)
    [[ $limit =~ ^[0-9]+$ ]] || limit=0
    limits[i]=$limit
    printf '#\tservice\t%s\t%s\n' "${services[i]}" "$limit" >> "$output"
done
for service in ${unsampled[@]+"${unsampled[@]}"}; do
    printf '#\tunsampled\t%s\n' "$service" >> "$output"
done
for i in ${services[@]+"${!services[@]}"}; do
    [[ ${kinds[i]} == cpu ]] && printf '#\tidle\t%s\n' "${services[i]}" >> "$output"
    resolve "$i"
done

while true; do
    started_by_parent || stop
    now=$(now_ms)
    for i in ${services[@]+"${!services[@]}"}; do
        if [[ ${kinds[i]} == cpu ]]; then
            # CPU alone; no docker stats fallback, which would slow every round.
            [[ -n ${cgroups[i]} && -r ${cgroups[i]}/cpu.stat ]] || resolve "$i"
            cpu=-
            if [[ -n ${cgroups[i]} && -r ${cgroups[i]}/cpu.stat ]]; then
                cpu=$(field "${cgroups[i]}/cpu.stat" usage_usec)
            fi
            printf '%s\t%s\tcpu\t%s\n' "$now" "${services[i]}" "$cpu" >> "$output"
            continue
        fi
        dir=${cgroups[i]}
        if [[ -z $dir || ! -r $dir/memory.current ]]; then
            # The container restarted or stopped: its old cgroup's kills carry over.
            if [[ -n $dir ]]; then
                kills_before[i]=$((kills_before[i] + last_kills[i]))
                last_kills[i]=0
            fi
            resolve "$i"
            dir=${cgroups[i]}
        fi
        if [[ -n $dir ]]; then
            current=$(< "$dir/memory.current") || continue
            inactive=$(field "$dir/memory.stat" inactive_file)
            kills=$(field "$dir/memory.events" oom_kill)
            # A count that went down is a new cgroup at the same path: a restart.
            if ((kills < last_kills[i])); then
                kills_before[i]=$((kills_before[i] + last_kills[i]))
            fi
            last_kills[i]=$kills
            working=$((current > inactive ? current - inactive : 0))
            cpu=-
            if [[ -r $dir/cpu.stat ]]; then cpu=$(field "$dir/cpu.stat" usage_usec); fi
        else
            read -r usage _ < <($DOCKER stats --no-stream --format '{{.MemUsage}}' \
                "${containers[i]}" 2> /dev/null) || continue
            [[ -n ${usage:-} ]] || continue
            working=$(bytes_of "$usage")
            kills=0
            cpu=-
        fi
        counted=$((kills + kills_before[i]))
        seen=$(events_of "$i")
        ((seen > counted)) && counted=$seen
        printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$now" "${services[i]}" "$working" "${limits[i]}" \
            "$counted" "$cpu" >> "$output"
    done
    sleep "$interval" &
    wait $! || true
done
