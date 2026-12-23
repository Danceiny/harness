#!/usr/bin/env python3
"""An input-addressed, immutable build cache with checkout-local writable output.

The compiler stand-in (`fixtures/compiler.py`) is deterministic. A cache entry is
keyed by every input: every regular file under the source tree (content and
relative path), the build flags, the target platform, the toolchain, and the
non-secret build environment. A changed input gives a different key; a missing
required input or a missing source tree is a miss, never a partial hit.

Entries are immutable once published (read-only files and directories), published
atomically after the producer exits 0, and populated under a per-key lock so two
concurrent builders compile once. A checkout never writes into the cache: it
copies the entry's outputs into its own writable output directory, so two
checkouts share the read-only entry and never share writable output.

Standard library only; no network.
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
COMPILER = HERE / "fixtures" / "compiler.py"
COMPILER_VERSION = "host104-compiler/1"
SCHEMA = "harness.host104.cache/v1"

SECRET_NAME = re.compile(
    r"(^|_)(token|secret|password|passwd|credential|credentials|api_?key|private_?key|auth)(_|$)",
    re.IGNORECASE,
)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(65536), b""):
            digest.update(block)
    return digest.hexdigest()


def is_secret_name(name: str) -> bool:
    return bool(SECRET_NAME.search(name))


def default_toolchain(**overrides) -> dict:
    """The non-secret build identity the cache key binds: compiler, OS, arch, libc, Node ABI,
    package manager. A different value is a different key; `None` overrides are left as `unknown`
    so a missing fact is visible in the key rather than silently defaulting to something."""
    toolchain = {
        "compiler": COMPILER_VERSION,
        "os": platform.system().lower(),
        "arch": platform.machine().lower(),
        "libc": _libc(),
        "node_abi": "unknown",
        "package_manager": "unknown",
    }
    toolchain.update(overrides)
    return toolchain


def _libc() -> str:
    try:
        name, version = platform.libc_ver()
    except Exception:  # pragma: no cover - platform quirk
        return "unknown"
    if name:
        return ("%s %s" % (name, version)).strip()
    return "unknown"


def regular_files(root: Path) -> list[str]:
    found = []
    for base, dirs, files in os.walk(root):
        dirs.sort()
        for name in sorted(files):
            path = Path(base) / name
            if path.is_file() and not path.is_symlink():
                found.append(path.relative_to(root).as_posix())
    return sorted(found)


def chmod_tree(root: Path, directory_mode: int, file_mode: int) -> None:
    """Make a tree writable (or read-only), deepest first for directories."""
    if not root.exists():
        return
    for base, dirs, files in os.walk(root, topdown=False):
        for name in files:
            os.chmod(Path(base) / name, file_mode)
        os.chmod(base, directory_mode)
    os.chmod(root, directory_mode)


@dataclass
class KeyResult:
    key: str | None
    inputs: dict[str, str] = field(default_factory=dict)
    missing: list[str] = field(default_factory=list)
    public_env: dict[str, str] = field(default_factory=dict)
    secret_env_names: list[str] = field(default_factory=list)
    toolchain: dict = field(default_factory=dict)
    flags: str = ""
    platform: str = ""

    @property
    def hit_possible(self) -> bool:
        return self.key is not None


@dataclass
class BuildResult:
    status: str  # "hit" | "miss" | "failed"
    key: str | None
    compiled: bool
    seconds: float
    reason: str = ""
    outputs: dict[str, str] = field(default_factory=dict)
    missing: list[str] = field(default_factory=list)
    entry: str | None = None
    stderr: str = ""
    materialized: list[str] = field(default_factory=list)


class BuildCache:
    def __init__(self, root: Path, compiler: Path = COMPILER):
        self.root = Path(root)
        self.compiler = Path(compiler)
        self.entries = self.root / "entries"
        self.locks = self.root / ".locks"
        self.tmp = self.root / ".tmp"

    # --- key ---------------------------------------------------------------------------------

    def key(
        self,
        source: Path,
        *,
        flags: str = "",
        platform_name: str = "",
        env: dict[str, str] | None = None,
        required: tuple[str, ...] | list[str] = (),
        toolchain: dict | None = None,
    ) -> KeyResult:
        source = Path(source)
        env = dict(env or {})
        toolchain = dict(toolchain) if toolchain is not None else default_toolchain()
        public_env = {name: value for name, value in env.items() if not is_secret_name(name)}
        secret_names = sorted(name for name in env if is_secret_name(name))
        missing: list[str] = []
        if not source.is_dir():
            missing.append(str(source))
            return KeyResult(
                key=None,
                missing=missing,
                public_env=public_env,
                secret_env_names=secret_names,
                toolchain=toolchain,
                flags=flags,
                platform=platform_name,
            )
        for item in required:
            if not (source / item).exists():
                missing.append(item)
        inputs: dict[str, str] = {}
        for relative in regular_files(source):
            inputs[relative] = sha256_file(source / relative)
        if not inputs:
            missing.append("<no inputs under %s>" % source.name)
        if missing:
            return KeyResult(
                key=None,
                inputs=inputs,
                missing=missing,
                public_env=public_env,
                secret_env_names=secret_names,
                toolchain=toolchain,
                flags=flags,
                platform=platform_name,
            )
        payload = {
            "schema": SCHEMA,
            "compiler": COMPILER_VERSION,
            "toolchain": toolchain,
            "flags": flags,
            "platform": platform_name,
            "env": public_env,
            "required": sorted(required),
            "inputs": inputs,
        }
        digest = sha256_bytes(json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8"))
        return KeyResult(
            key=digest,
            inputs=inputs,
            public_env=public_env,
            secret_env_names=secret_names,
            toolchain=toolchain,
            flags=flags,
            platform=platform_name,
        )

    # --- lookup ------------------------------------------------------------------------------

    def entry_dir(self, key: str) -> Path:
        return self.entries / key

    def lookup(self, key: str) -> dict | None:
        """The manifest of a complete, intact entry for `key`, or None (a miss)."""
        directory = self.entry_dir(key)
        manifest_path = directory / "manifest.json"
        if not manifest_path.is_file():
            return None
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        if manifest.get("key") != key:
            return None
        outputs = manifest.get("outputs")
        if not isinstance(outputs, dict) or not outputs:
            return None
        for relative, expected in outputs.items():
            path = directory / relative
            if not path.is_file() or path.is_symlink():
                return None
            if sha256_file(path) != expected:
                return None
        return manifest

    # --- build -------------------------------------------------------------------------------

    def build(
        self,
        source: Path,
        dest: Path | None = None,
        *,
        flags: str = "",
        platform_name: str = "",
        env: dict[str, str] | None = None,
        required: tuple[str, ...] | list[str] = (),
        toolchain: dict | None = None,
        work: int = 100000,
        fail: bool = False,
        sleep: float = 0.0,
        counter: Path | None = None,
    ) -> BuildResult:
        started = time.perf_counter()
        computed = self.key(
            source,
            flags=flags,
            platform_name=platform_name,
            env=env,
            required=required,
            toolchain=toolchain,
        )
        if computed.key is None:
            return BuildResult(
                status="miss",
                key=None,
                compiled=False,
                seconds=time.perf_counter() - started,
                reason="missing input: " + ", ".join(computed.missing),
                missing=computed.missing,
            )
        key = computed.key
        self.entries.mkdir(parents=True, exist_ok=True)
        self.locks.mkdir(parents=True, exist_ok=True)
        self.tmp.mkdir(parents=True, exist_ok=True)
        lock_path = self.locks / ("%s.lock" % key)
        with open(lock_path, "w", encoding="utf-8") as lock:
            fcntl.flock(lock.fileno(), fcntl.LOCK_EX)
            try:
                manifest = self.lookup(key)
                if manifest is not None:
                    materialized = self.materialize(key, dest) if dest is not None else []
                    return BuildResult(
                        status="hit",
                        key=key,
                        compiled=False,
                        seconds=time.perf_counter() - started,
                        outputs=dict(manifest["outputs"]),
                        entry=str(self.entry_dir(key)),
                        materialized=materialized,
                    )
                staged = Path(tempfile.mkdtemp(prefix="%s-" % key[:12], dir=self.tmp))
                try:
                    command = [
                        sys.executable,
                        str(self.compiler),
                        "--source",
                        str(source),
                        "--out",
                        str(staged),
                        "--flags=%s" % flags,
                        "--platform=%s" % platform_name,
                        "--work=%d" % work,
                    ]
                    for name, value in sorted(computed.public_env.items()):
                        command.append("--env=%s=%s" % (name, value))
                    if counter is not None:
                        command.extend(["--counter", str(counter)])
                    if sleep > 0:
                        command.extend(["--sleep", str(sleep)])
                    if fail:
                        command.append("--fail")
                    finished = subprocess.run(command, capture_output=True, text=True)
                    if finished.returncode != 0:
                        return BuildResult(
                            status="failed",
                            key=key,
                            compiled=True,
                            seconds=time.perf_counter() - started,
                            reason="compiler exited %d" % finished.returncode,
                            stderr=(finished.stderr or "").strip(),
                        )
                    compiled_manifest = json.loads((staged / "manifest.json").read_text(encoding="utf-8"))
                    if compiled_manifest.get("inputs") != computed.inputs:
                        raise RuntimeError("compiler saw different inputs than the key was computed from")
                    manifest = {
                        "schema": SCHEMA,
                        "key": key,
                        "compiler": COMPILER_VERSION,
                        "toolchain": computed.toolchain,
                        "flags": flags,
                        "platform": platform_name,
                        "env": computed.public_env,
                        "secret_env_names": computed.secret_env_names,
                        "required": sorted(required),
                        "inputs": computed.inputs,
                        "outputs": compiled_manifest["outputs"],
                    }
                    (staged / "manifest.json").write_text(
                        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
                    )
                    target = self.entry_dir(key)
                    if target.exists():
                        # Only a corrupt entry reaches here (lookup already failed): clear it.
                        chmod_tree(target, 0o755, 0o644)
                        shutil.rmtree(target)
                    # Rename while still writable: macOS needs write permission on a
                    # directory to move it; make it read-only once it is in place.
                    os.rename(staged, target)
                    chmod_tree(target, 0o555, 0o444)
                    materialized = self.materialize(key, dest) if dest is not None else []
                    return BuildResult(
                        status="miss",
                        key=key,
                        compiled=True,
                        seconds=time.perf_counter() - started,
                        outputs=dict(manifest["outputs"]),
                        entry=str(target),
                        materialized=materialized,
                    )
                finally:
                    if staged.exists():
                        chmod_tree(staged, 0o755, 0o644)
                        shutil.rmtree(staged, ignore_errors=True)
            finally:
                fcntl.flock(lock.fileno(), fcntl.LOCK_UN)

    # --- materialize -------------------------------------------------------------------------

    def materialize(self, key: str, dest: Path) -> list[str]:
        """Copy an entry's outputs into a checkout-local writable directory.

        Never a symlink or hard link to the cache: the checkout owns its output tree.
        """
        manifest = self.lookup(key)
        if manifest is None:
            raise FileNotFoundError("cache entry %s is missing or corrupt" % key)
        dest = Path(dest)
        if dest.exists():
            if dest.is_symlink() or dest.is_file():
                raise ValueError("output directory must be a real directory: %s" % dest)
            chmod_tree(dest, 0o755, 0o644)
            shutil.rmtree(dest)
        dest.mkdir(parents=True, exist_ok=True)
        written = []
        for relative in sorted(manifest["outputs"]):
            source = self.entry_dir(key) / relative
            target = dest / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
            os.chmod(target, 0o644)
            written.append(relative)
        return written


def remove_tree(root: Path) -> None:
    """Remove a tree that may contain read-only cache entries."""
    chmod_tree(Path(root), 0o755, 0o644)
    shutil.rmtree(root, ignore_errors=True)
