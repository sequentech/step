# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
#
# Sourced by the run scripts, for --down on a host without a step-robot that has project-lock:
# the claim `step-robot project-lock` takes, taken with flock(1) on the same lock file
# (/tmp/step-e2e-project-locks-<uid>/<project>, in a private directory), so the two exclude each
# other. Removing a stack needs only Docker; it still must not race a run on the same project.
# Bash 3.2.

# project_lock_file NAME: prints NAME's lock file, its private directory made if needed.
project_lock_file() {
    local directory mode
    directory=/tmp/step-e2e-project-locks-$(id -u)
    [[ $1 =~ ^[a-z0-9][a-z0-9_-]*$ ]] || { echo "Invalid Compose project: $1" >&2; return 1; }
    mkdir -m 700 "$directory" 2> /dev/null || true
    mode=$(ls -ld "$directory" 2> /dev/null) || mode=''
    if [[ -L $directory || ! -d $directory || ! -O $directory || ${mode:4:6} != ------ ]]; then
        echo "Project lock directory must be private: $directory" >&2
        return 1
    fi
    printf '%s\n' "$directory/$1"
}

# flock_check NAME: whether this process inherited NAME's claim, as
# `step-robot project-lock --check NAME`: STEP_E2E_PROJECT_LOCK_FD names a descriptor of the
# lock file that holds its lock.
flock_check() {
    local file descriptor=${STEP_E2E_PROJECT_LOCK_FD:-}
    file=$(project_lock_file "$1") || return 1
    [[ $descriptor =~ ^[0-9]+$ && /dev/fd/$descriptor -ef $file ]] || return 1
    flock --nonblock "$descriptor"
}

# flock_claim NAME: keeps an inherited claim of NAME, or claims it on descriptor 7 without
# waiting, for this process and every process it starts (STEP_E2E_PROJECT_LOCK_FD=7).
flock_claim() {
    local file
    if flock_check "$1"; then return 0; fi
    file=$(project_lock_file "$1") || return 1
    if [[ -L $file ]]; then
        echo "Project lock is a symbolic link: $file" >&2
        return 1
    fi
    (umask 077 && : >> "$file") || return 1
    exec 7< "$file" || return 1
    if ! flock --nonblock 7; then
        exec 7<&-
        echo "Project $1 is already claimed by another run" >&2
        return 1
    fi
    export STEP_E2E_PROJECT_LOCK_FD=7
}
