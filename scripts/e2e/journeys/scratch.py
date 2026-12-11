# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Temporary files of a lane run: one root, private directories under it, executables never copied per case.

run.sh points TMPDIR and STEP_E2E_TMP_ROOT at the same directory inside the driver, so every
`tempfile` call of a library lands under it, and the lane guard removes it when the lane ends.
Without STEP_E2E_TMP_ROOT, as when a library is used directly, the root is a private directory of
the process (mode 0700, unpredictable name) removed when the process exits.
"""

import atexit
import fcntl
import hashlib
import os
import shutil
import tempfile
from pathlib import Path

ROOT_VARIABLE = "STEP_E2E_TMP_ROOT"
ROOT_PREFIX = "step-e2e-"
SHARED = "executables"
_process_root = None


def run_root():
    """The lane's root, or, outside a lane, a private root of this process removed when it exits."""
    global _process_root
    value = os.environ.get(ROOT_VARIABLE)
    if value:
        root = Path(value)
        root.mkdir(parents=True, exist_ok=True)
        return root
    if _process_root is None or not _process_root.is_dir():
        _process_root = Path(tempfile.mkdtemp(prefix=f"{ROOT_PREFIX}process-"))
        atexit.register(remove, _process_root)
    return _process_root


def private_directory(prefix):
    """A directory only this owner writes to, under the run root."""
    return Path(tempfile.mkdtemp(prefix=prefix, dir=run_root()))


def remove(path):
    if path is not None:
        shutil.rmtree(path, ignore_errors=True)


def digest(path):
    """SHA-256 of a file's content: the identity of a shared copy, whatever its size and times."""
    sha = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            sha.update(block)
    return sha.hexdigest()


def shared_copy(source):
    """One copy of `source` per run root and content digest, made once and reused after.

    A lock beside the copy makes a concurrent first use wait for the first copy instead of making
    its own.
    """
    source = Path(source)
    cache = run_root() / SHARED / digest(source)
    target = cache / source.name
    if target.exists():
        return target
    cache.mkdir(parents=True, exist_ok=True)
    with open(cache / ".lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if target.exists():
            return target
        staging = Path(tempfile.mkdtemp(prefix=".staging-", dir=cache))
        try:
            shutil.copy2(source, staging / source.name)
            (staging / source.name).chmod(0o555)
            os.replace(staging / source.name, target)
        finally:
            remove(staging)
    return target


def link_executable(source, directory):
    """`source` under a private name in `directory`, sharing its bytes.

    step-cli keeps its configuration beside the path it was started from, so each session needs
    its own path; a hard link gives it one without another copy of the binary. A link across file
    systems is refused, so the run root keeps one shared copy to link from.
    """
    source, target = Path(source), Path(directory) / Path(source).name
    try:
        os.link(source, target)
    except OSError:
        os.link(shared_copy(source), target)
    return target


def usage(path=None):
    """Bytes under `path` (the run root by default), each hard-linked file counted once."""
    seen, total = set(), 0
    for folder, _, files in os.walk(path or run_root()):
        for name in files:
            try:
                status = os.lstat(os.path.join(folder, name))
            except FileNotFoundError:
                continue
            if (status.st_dev, status.st_ino) not in seen:
                seen.add((status.st_dev, status.st_ino))
                total += status.st_size
    return total


def space_report(path=None):
    """Free space beside the run root and what the root holds, for a disk-full diagnosis."""
    root = Path(path or run_root())
    free = shutil.disk_usage(root).free // (1024 * 1024)
    return f"{free} MiB free under {root}, which holds {usage(root) // (1024 * 1024)} MiB of temporary files"


def dedicated_root():
    """The run root when run.sh set one up for this lane, which is the only root ever removed."""
    value = os.environ.get(ROOT_VARIABLE)
    if not value:
        return None
    root = Path(value)
    return root if root.name.startswith(ROOT_PREFIX) else None
