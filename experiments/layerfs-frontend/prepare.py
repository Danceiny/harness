"""Coordinate one immutable prepared LayerFS project on a local Mac/Linux disk."""

import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import stat
import subprocess
import tempfile
from typing import Callable


INSTALL = ("npm", "ci", "--offline", "--ignore-scripts", "--no-audit", "--no-fund")


def _runtime():
    def read(*args):
        return subprocess.check_output(args, text=True, cwd="/").strip()

    return [
        platform.system(), platform.machine(), platform.libc_ver(),
        read("node", "-p", "JSON.stringify([process.platform,process.arch,process.version,process.versions.modules])"),
        read("npm", "--version"),
    ]


def _key(source: Path, runtime) -> str:
    """Hash sanitized inputs. Outputs are supplied by the producer."""
    digest = hashlib.sha256()

    def record(value):
        digest.update(json.dumps(value, separators=(",", ":")).encode("ascii") + b"\n")

    record(["frontend-v2", runtime, INSTALL])

    def visit(directory):
        for path in sorted(directory.iterdir()):
            if path.name in {".git", "node_modules", "dist"}:
                continue
            mode = path.lstat().st_mode
            name = path.relative_to(source).as_posix()
            if stat.S_ISDIR(mode):
                record(["directory", name])
                visit(path)
            elif stat.S_ISREG(mode):
                content = hashlib.sha256()
                with path.open("rb") as stream:
                    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                        content.update(chunk)
                record(["file", name, stat.S_IMODE(mode), content.hexdigest()])
            else:
                raise ValueError("expected sanitized source with regular files only")

    visit(source)
    return digest.hexdigest()


def ensure(root: Path, source: Path, producer: Callable[[], object]) -> str:
    """Root is private local coordination state outside the input tree.

    Producer must return only after committing the prepared project, raise on
    failure and tolerate retry after a crash before marker publication.
    """
    source = source.resolve(strict=True)
    root = root.resolve()
    if root == source or source in root.parents:
        raise ValueError("coordination root must be outside the source tree")
    root.mkdir(parents=True, exist_ok=True)
    with (root / ".prepare.lock").open("a+b") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        runtime = _runtime()
        key = _key(source, runtime)
        marker = root / ".prepare.ready"
        try:
            prior = marker.read_bytes()
        except FileNotFoundError:
            pass
        else:
            if prior != key.encode("ascii"):
                raise RuntimeError("prepared project inputs changed, use a new root")
            return key
        producer()
        if key != _key(source, _runtime()):
            raise RuntimeError("source or installation environment changed during preparation")
        with tempfile.NamedTemporaryFile(dir=root, delete=False) as stream:
            temp = Path(stream.name)
            try:
                stream.write(key.encode("ascii"))
                stream.flush()
                os.fsync(stream.fileno())
                os.replace(temp, marker)
            finally:
                temp.unlink(missing_ok=True)
        return key
