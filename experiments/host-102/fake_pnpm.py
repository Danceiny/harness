#!/usr/bin/env python3
"""A deterministic stand-in for the subset of pnpm this experiment exercises.

It is NOT pnpm. It reads the same `pnpm-lock.yaml` v9 subset and workspace layout the fixture
writes (which real pnpm 10.15.1 accepts with `--frozen-lockfile`), populates a content-addressed
store laid out like pnpm's (`store/v10/files/<sha512[:2]>/<sha512[2:]>`), imports files by
hardlink or copy into each checkout's own `node_modules/.pnpm`, applies `patchedDependencies`,
creates the same relative symlinks, runs lifecycle scripts gated by `onlyBuiltDependencies`, and
honours `--frozen-lockfile`, `--offline`, `--ignore-scripts`, `--store-dir`,
`--package-import-method` and `rebuild --pending`.

Semantics implemented (see experiments/host-102/README.md for the measured comparison with real
pnpm): frozen lockfile check against workspace manifests; offline-only `file:` tarballs;
sha512 tarball integrity; sha512 content-addressed store; hardlink import for packages without
lifecycle scripts or patches, local copy for patched packages and packages with lifecycle
scripts; relative symlinks in the root and per-workspace `node_modules`; `onlyBuiltDependencies`
gating; `pendingBuilds` for `--ignore-scripts`; `rebuild --pending`.

Fault injection for tests (never used in normal runs):
  HOST102_FAULT=kill-after-store  SIGKILL self after populating the store, before linking
  HOST102_FAULT=hold              write HOST102_HOLD_MARKER and wait for HOST102_RELEASE_FILE
  HOST102_PNPM_LOG=FILE           append one JSON line per invocation (argv, cwd)
  HOST102_ENV_DUMP=FILE           append the sorted environment variable names seen by the child
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import time
from pathlib import Path

DEFAULT_VERSION = "10.15.1"
SCRIPT_KEYS = ("preinstall", "install", "postinstall")


def fail(message, code=1):
    sys.stderr.write("fake-pnpm: %s\n" % message)
    raise SystemExit(code)


def log_invocation(argv, cwd):
    log = os.environ.get("HOST102_PNPM_LOG")
    if log:
        with open(log, "a", encoding="utf-8") as handle:
            handle.write(json.dumps({"argv": argv, "cwd": str(cwd), "pid": os.getpid()}) + "\n")
    dump = os.environ.get("HOST102_ENV_DUMP")
    if dump:
        with open(dump, "a", encoding="utf-8") as handle:
            handle.write(json.dumps({"argv": argv, "env_keys": sorted(os.environ)}) + "\n")


def fault(name):
    return os.environ.get("HOST102_FAULT") == name


# --- a small YAML subset reader ---------------------------------------------------------------

def unquote(value):
    if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
        return value[1:-1]
    return value


def parse_scalar(value):
    value = value.strip()
    if value == "{}":
        return {}
    if value == "[]":
        return []
    if value.startswith("{") and value.endswith("}"):
        result = {}
        inner = value[1:-1].strip()
        if inner:
            for part in inner.split(", "):
                if ": " in part:
                    key, item = part.split(": ", 1)
                    result[unquote(key.strip())] = parse_scalar(item)
        return result
    return unquote(value)


def parse_yaml_subset(text):
    lines = []
    for raw in text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        lines.append((indent, raw.strip()))
    if not lines:
        return {}
    value, _ = parse_block(lines, 0, lines[0][0])
    return value


def parse_block(lines, index, indent):
    if index >= len(lines):
        return {}, index
    if lines[index][1].startswith("- "):
        items = []
        while index < len(lines) and lines[index][0] == indent and lines[index][1].startswith("- "):
            items.append(parse_scalar(lines[index][1][2:].strip()))
            index += 1
        return items, index
    mapping = {}
    while index < len(lines) and lines[index][0] == indent:
        line = lines[index][1]
        if line.startswith("- "):
            break
        if line.endswith(":") and ": " not in line:
            key = unquote(line[:-1].strip())
            index += 1
            if index < len(lines) and lines[index][0] > indent:
                value, index = parse_block(lines, index, lines[index][0])
            else:
                value = {}
            mapping[key] = value
        elif ": " in line:
            key, rest = line.split(": ", 1)
            mapping[unquote(key.strip())] = parse_scalar(rest.strip())
            index += 1
        else:
            index += 1
    return mapping, index


def parse_workspace(text):
    doc = parse_yaml_subset(text)
    packages = doc.get("packages", [])
    if isinstance(packages, str):
        packages = [packages]
    return [str(p) for p in packages]


# --- workspace and lockfile -------------------------------------------------------------------

def read_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def workspace_packages(root):
    """Returns [(relative path, package.json)] for the root and every matched workspace package."""
    root = Path(root)
    result = [(".", read_json(root / "package.json"))]
    workspace_file = root / "pnpm-workspace.yaml"
    if not workspace_file.exists():
        return result
    for pattern in parse_workspace(workspace_file.read_text(encoding="utf-8")):
        if pattern.endswith("/*"):
            base = root / pattern[:-2]
            if not base.is_dir():
                continue
            for child in sorted(base.iterdir()):
                manifest = child / "package.json"
                if child.is_dir() and manifest.is_file():
                    result.append((child.relative_to(root).as_posix(), read_json(manifest)))
        else:
            manifest = root / pattern / "package.json"
            if manifest.is_file():
                result.append((Path(pattern).as_posix(), read_json(manifest)))
    return result


def dep_sections(manifest):
    for section in ("dependencies", "devDependencies", "optionalDependencies"):
        deps = manifest.get(section) or {}
        if deps:
            yield section, deps


def frozen_mismatch(root, lock):
    """Returns a reason string when the lockfile does not match the workspace manifests."""
    if not lock:
        return "pnpm-lock.yaml is absent"
    importers = lock.get("importers") or {}
    expected = {}
    for rel, manifest in workspace_packages(root):
        sections = {}
        for section, deps in dep_sections(manifest):
            sections[section] = dict(deps)
        expected[rel] = sections
    if set(importers) != set(expected):
        return "importers differ: lockfile has %s, workspace has %s" % (
            sorted(importers), sorted(expected))
    for rel, sections in expected.items():
        locked = importers.get(rel) or {}
        for section in ("dependencies", "devDependencies", "optionalDependencies"):
            want = sections.get(section, {})
            have = {name: entry.get("specifier") for name, entry in (locked.get(section) or {}).items()}
            if want != have:
                return "%s %s specifiers differ: lockfile %s, manifest %s" % (
                    rel, section, have, want)
    return None


def package_name_from_key(key):
    """`local-dep@file:vendor/x.tgz` -> `local-dep` (scoped names keep `@scope/`)."""
    body = key.split("(patch_hash=")[0]
    if body.startswith("@"):
        slash = body.find("/")
        at = body.find("@", slash)
    else:
        at = body.find("@")
    return body[:at] if at > 0 else body


def split_patch(key):
    match = re.match(r"^(.*)\(patch_hash=([0-9a-f]+)\)$", key)
    if match:
        return match.group(1), match.group(2)
    return key, None


def virtual_name(key):
    base, patch = split_patch(key)
    name = package_name_from_key(base)
    version = base[len(name) + 1:]
    out = "%s@%s" % (name, version.replace("/", "+").replace(":", "+"))
    if patch:
        out += "_patch_hash=" + patch
    return out


# --- tarballs and patches ---------------------------------------------------------------------

def read_tarball(path):
    """Returns ({relative path: (bytes, mode)}, manifest dict)."""
    files = {}
    manifest = None
    with tarfile.open(path, "r:gz") as tar:
        for member in tar.getmembers():
            if not member.isfile():
                continue
            name = member.name
            if name.startswith("package/"):
                name = name[len("package/"):]
            data = tar.extractfile(member).read()
            files[name] = (data, member.mode & 0o777)
            if name == "package.json":
                manifest = json.loads(data.decode("utf-8"))
    if manifest is None:
        fail("tarball %s has no package.json" % path)
    return files, manifest


def apply_unified_patch(original, patch_text):
    """Line-based unified diff applier; enough for the fixture's single-line patches."""
    lines = original.splitlines(keepends=True)
    patch_lines = patch_text.splitlines(keepends=True)
    out = []
    cursor = 0
    index = 0
    while index < len(patch_lines):
        line = patch_lines[index]
        if line.startswith("--- ") or line.startswith("+++ "):
            index += 1
            continue
        match = re.match(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", line)
        if not match:
            index += 1
            continue
        old_start = int(match.group(1))
        index += 1
        hunk = []
        while index < len(patch_lines) and not patch_lines[index].startswith("@@"):
            hunk.append(patch_lines[index])
            index += 1
        start = max(old_start - 1, 0)
        if start < cursor:
            fail("overlapping patch hunks")
        out.extend(lines[cursor:start])
        position = start
        for hunk_line in hunk:
            if hunk_line.startswith("\\"):
                continue
            tag, body = hunk_line[:1], hunk_line[1:]
            if tag == " ":
                if position >= len(lines) or lines[position] != body:
                    fail("patch context mismatch at line %d" % (position + 1))
                out.append(lines[position])
                position += 1
            elif tag == "-":
                if position >= len(lines) or lines[position] != body:
                    fail("patch removal mismatch at line %d" % (position + 1))
                position += 1
            elif tag == "+":
                out.append(body)
        cursor = position
    out.extend(lines[cursor:])
    return "".join(out)


def apply_patch_files(files, patch_text):
    """Applies a unified patch to a {path: (bytes, mode)} mapping."""
    chunks = []
    current = None
    for line in patch_text.splitlines(keepends=True):
        if line.startswith("--- "):
            current = {"old": line[4:].strip().split("\t")[0], "lines": []}
            chunks.append(current)
        elif line.startswith("+++ ") and current is not None:
            current["new"] = line[4:].strip().split("\t")[0]
        elif current is not None:
            current["lines"].append(line)
    result = dict(files)
    for chunk in chunks:
        old = chunk["old"]
        if old.startswith("a/"):
            old = old[2:]
        new = chunk.get("new", old)
        if new.startswith("b/"):
            new = new[2:]
        if old not in result:
            fail("patch target %s not in package" % old)
        data, mode = result[old]
        patched = apply_unified_patch(data.decode("utf-8"), "".join(chunk["lines"]))
        result[new] = (patched.encode("utf-8"), mode)
        if new != old:
            result.pop(old, None)
    return result


# --- store and import -------------------------------------------------------------------------

def sha512_hex(data):
    return hashlib.sha512(data).hexdigest()


def store_root(store):
    return store / "v10"


def store_file_path(store, digest_hex):
    return store_root(store) / "files" / digest_hex[:2] / digest_hex[2:]


def write_store_file(store, data, mode):
    digest = sha512_hex(data)
    path = store_file_path(store, digest)
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(path.name + ".tmp-%d" % os.getpid())
        tmp.write_bytes(data)
        os.chmod(tmp, mode or 0o644)
        os.replace(tmp, path)
    return digest


def ensure_manifest_in_store(store, package, version, files):
    """Writes a small index record so the store is self-describing like pnpm's."""
    index = store_root(store) / "index"
    index.mkdir(parents=True, exist_ok=True)
    record = {
        "name": package,
        "version": version,
        "files": {
            rel: {"sha512": sha512_hex(data), "size": len(data), "mode": mode}
            for rel, (data, mode) in sorted(files.items())
        },
    }
    name = hashlib.sha256(("%s@%s" % (package, version)).encode("utf-8")).hexdigest()
    (index / (name + ".json")).write_text(json.dumps(record, sort_keys=True), encoding="utf-8")


def import_file(store, dest, data, mode, method):
    digest = sha512_hex(data)
    source = store_file_path(store, digest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() or dest.is_symlink():
        dest.unlink()
    if method == "hardlink":
        try:
            os.link(source, dest)
        except OSError as error:
            fail("cannot hardlink from store %s to %s: %s (store volume is not compatible)"
                 % (source, dest, error))
    else:
        shutil.copyfile(source, dest)
        os.chmod(dest, mode or 0o644)


def make_symlink(target, link):
    link.parent.mkdir(parents=True, exist_ok=True)
    if link.exists() or link.is_symlink():
        link.unlink()
    os.symlink(target, link)


def rel_link(from_dir, to_path):
    return os.path.relpath(to_path, from_dir)


def link_relative(link_path, target):
    """Relative symlink target computed from the link's own directory (scoped names included)."""
    return os.path.relpath(str(target), str(Path(link_path).parent))


# --- lifecycle scripts ------------------------------------------------------------------------

def package_scripts(manifest):
    scripts = manifest.get("scripts") or {}
    return {key: scripts[key] for key in SCRIPT_KEYS if scripts.get(key)}


def run_scripts(package_dir, manifest, only_built):
    name = manifest.get("name", "")
    scripts = package_scripts(manifest)
    if not scripts:
        return False
    if only_built is None or name not in only_built:
        return False
    env = dict(os.environ)
    env["npm_package_name"] = name
    env["npm_package_version"] = manifest.get("version", "")
    env["INIT_CWD"] = str(package_dir)
    for key in SCRIPT_KEYS:
        if key not in scripts:
            continue
        proc = subprocess.run(["sh", "-c", scripts[key]], cwd=str(package_dir), env=env,
                              capture_output=True, text=True)
        if proc.returncode != 0:
            sys.stderr.write("fake-pnpm: %s %s failed (exit %d): %s\n"
                             % (name, key, proc.returncode, proc.stderr.strip()))
            raise SystemExit(1)
    return True


# --- install ----------------------------------------------------------------------------------

def parse_install_args(argv):
    options = {
        "frozen": False,
        "offline": False,
        "ignore_scripts": False,
        "store_dir": None,
        "import_method": "auto",
    }
    index = 0
    while index < len(argv):
        word = argv[index]
        if word == "--frozen-lockfile":
            options["frozen"] = True
        elif word == "--no-frozen-lockfile":
            options["frozen"] = False
        elif word in ("--offline", "--prefer-offline"):
            options["offline"] = True
        elif word == "--ignore-scripts":
            options["ignore_scripts"] = True
        elif word == "--store-dir":
            index += 1
            options["store_dir"] = argv[index]
        elif word.startswith("--store-dir="):
            options["store_dir"] = word.split("=", 1)[1]
        elif word == "--package-import-method":
            index += 1
            options["import_method"] = argv[index]
        elif word.startswith("--package-import-method="):
            options["import_method"] = word.split("=", 1)[1]
        elif word.startswith("--config.side-effects-cache=") or word in (
                "--config.side-effects-cache", "--reporter=append-only", "--no-color"):
            pass
        else:
            fail("unsupported argument %r" % word, 2)
        index += 1
    return options


def resolve_lock(root, lock):
    """Returns {snapshot_key: {...}} from the lockfile's snapshots (or packages) plus patches."""
    packages = lock.get("packages") or {}
    snapshots = lock.get("snapshots") or {}
    patched = lock.get("patchedDependencies") or {}
    entries = {}
    keys = list(snapshots) if snapshots else list(packages)
    for key in keys:
        base_key, patch_hash = split_patch(key)
        source = packages.get(base_key) or packages.get(key) or {}
        name = package_name_from_key(base_key)
        version = base_key[len(name) + 1:]
        resolution = source.get("resolution") or {}
        entries[key] = {
            "key": key,
            "base_key": base_key,
            "name": name,
            "version": version,
            "patch_hash": patch_hash,
            "resolution": resolution,
            "virtual": virtual_name(key),
        }
    return entries, patched


def cmd_install(argv, cwd):
    options = parse_install_args(argv)
    root = Path(cwd).resolve()
    if not (root / "package.json").is_file():
        fail("no package.json in %s" % root)
    version = os.environ.get("HOST102_FAKE_PNPM_VERSION", DEFAULT_VERSION)
    root_manifest = read_json(root / "package.json")
    pinned = root_manifest.get("packageManager")
    if pinned and pinned != "pnpm@" + version:
        fail("packageManager %s does not match this pnpm %s" % (pinned, version))
    if options["store_dir"] is None:
        fail("--store-dir is required in this stand-in (never touches a real store)")
    store = Path(options["store_dir"]).resolve()
    store.mkdir(parents=True, exist_ok=True)

    lock_path = root / "pnpm-lock.yaml"
    lock = parse_yaml_subset(lock_path.read_text(encoding="utf-8")) if lock_path.is_file() else None
    if options["frozen"]:
        mismatch = frozen_mismatch(root, lock)
        if mismatch:
            fail("ERR_PNPM_OUTDATED_LOCKFILE Cannot install with frozen-lockfile: %s" % mismatch)
    if lock is None:
        fail("ERR_PNPM_NO_LOCKFILE pnpm-lock.yaml is absent; this stand-in never resolves")
    if not options["offline"]:
        fail("this stand-in only runs offline")

    entries, patched = resolve_lock(root, lock)
    resolved = {}
    for key, entry in entries.items():
        resolution = entry["resolution"]
        tarball = resolution.get("tarball", "")
        integrity = resolution.get("integrity", "")
        if not tarball.startswith("file:"):
            fail("ERR_PNPM_NO_OFFLINE_TARBALL %s resolves to %r; only local file: tarballs work offline"
                 % (key, tarball))
        path = (root / tarball[len("file:"):]).resolve()
        if not path.is_file():
            fail("ERR_PNPM_NO_OFFLINE_TARBALL %s: tarball %s is missing" % (key, path))
        data = path.read_bytes()
        actual = "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode("ascii")
        if integrity and integrity != actual:
            fail("ERR_PNPM_TARBALL_INTEGRITY %s: lockfile has %s, tarball is %s"
                 % (key, integrity, actual))
        files, manifest = read_tarball(str(path))
        patch_spec = "%s@%s" % (manifest.get("name", entry["name"]),
                                manifest.get("version", entry["version"]))
        patch_hash = entry["patch_hash"]
        if patch_spec in patched:
            expected = patched[patch_spec]
            patch_rel = expected.get("path") if isinstance(expected, dict) else str(expected)
            expected_hash = expected.get("hash") if isinstance(expected, dict) else None
            patch_path = root / patch_rel
            if not patch_path.is_file():
                fail("patch file %s is missing" % patch_path)
            patch_text = patch_path.read_text(encoding="utf-8")
            actual_hash = hashlib.sha256(patch_text.encode("utf-8")).hexdigest()
            if expected_hash and actual_hash != expected_hash:
                fail("ERR_PNPM_LOCKFILE_CONFIG_MISMATCH %s: lockfile hash %s, patch file %s"
                     % (patch_spec, expected_hash, actual_hash))
            if patch_hash and actual_hash != patch_hash:
                fail("ERR_PNPM_PATCH_HASH_MISMATCH %s: lockfile snapshot %s, patch file %s"
                     % (patch_spec, patch_hash, actual_hash))
            patch_hash = actual_hash
            files = apply_patch_files(files, patch_text)
        # Store always holds the unpatched tarball content (patched files stay checkout-local).
        raw_files, _ = read_tarball(str(path))
        for rel, (data_bytes, mode) in raw_files.items():
            write_store_file(store, data_bytes, mode)
        ensure_manifest_in_store(store, entry["name"], entry["version"], files)
        resolved[key] = {
            "key": key,
            "name": entry["name"],
            "version": entry["version"],
            "files": files,
            "manifest": manifest,
            "patch_hash": patch_hash,
            "virtual": entry["virtual"],
        }

    if fault("kill-after-store"):
        os.kill(os.getpid(), signal.SIGKILL)
    if fault("hold"):
        marker = os.environ.get("HOST102_HOLD_MARKER")
        if marker:
            Path(marker).write_text(str(os.getpid()), encoding="utf-8")
        release = os.environ.get("HOST102_RELEASE_FILE", "")
        deadline = time.time() + 1800  # the test lets go long before: this ends a holder nobody waits for
        while time.time() < deadline:
            if release and Path(release).exists():
                break
            time.sleep(0.05)

    only_built = (root_manifest.get("pnpm") or {}).get("onlyBuiltDependencies")
    only_built = set(only_built) if isinstance(only_built, list) else None
    method = options["import_method"]
    if method in ("auto", "clone"):
        method = "copy"
    if method not in ("hardlink", "copy"):
        fail("unsupported --package-import-method %r" % method)

    node_modules = root / "node_modules"
    virtual_store = node_modules / ".pnpm"
    virtual_store.mkdir(parents=True, exist_ok=True)
    if virtual_store.exists():
        shutil.rmtree(virtual_store)
    virtual_store.mkdir(parents=True)
    for entry in list(node_modules.iterdir()):
        if entry.name == ".pnpm":
            continue
        if entry.is_symlink() or entry.is_file():
            entry.unlink()
        elif entry.is_dir():
            shutil.rmtree(entry)

    pending = []
    for key in sorted(resolved):
        pkg = resolved[key]
        pkg_dir = virtual_store / pkg["virtual"] / "node_modules" / pkg["name"]
        scripts = package_scripts(pkg["manifest"])
        writable = pkg["patch_hash"] is not None or bool(scripts)
        for rel, (data, mode) in pkg["files"].items():
            dest = pkg_dir / rel
            if writable:
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)
                os.chmod(dest, mode or 0o644)
            else:
                import_file(store, dest, data, mode, method)
        if scripts:
            if only_built is not None and pkg["name"] in only_built:
                if options["ignore_scripts"]:
                    pending.append(pkg["name"])
                else:
                    run_scripts(pkg_dir, pkg["manifest"], only_built)

    hoisted = virtual_store / "node_modules"
    hoisted.mkdir(parents=True)
    for key in sorted(resolved):
        pkg = resolved[key]
        target = Path("..") / pkg["virtual"] / "node_modules" / pkg["name"]
        make_symlink(str(target), hoisted / pkg["name"])
    workspace = {manifest.get("name"): rel for rel, manifest in workspace_packages(root) if rel != "."}
    for name, rel in sorted(workspace.items()):
        link = hoisted / name
        make_symlink(link_relative(link, root / rel), link)

    importers = lock.get("importers") or {}
    for rel, manifest in workspace_packages(root):
        importer_dir = root if rel == "." else root / rel
        locked = importers.get(rel) or {}
        nm = importer_dir / "node_modules"
        nm.mkdir(parents=True, exist_ok=True)
        for section, deps in dep_sections(manifest):
            for dep_name, specifier in deps.items():
                entry = (locked.get(section) or {}).get(dep_name)
                if entry is None:
                    continue
                version_spec = entry.get("version", "")
                link = nm / dep_name
                if version_spec.startswith("link:"):
                    target = (importer_dir / version_spec[len("link:"):]).resolve()
                    make_symlink(link_relative(link, target), link)
                    continue
                if specifier.startswith("workspace:") and dep_name in workspace:
                    target = root / workspace[dep_name]
                    make_symlink(link_relative(link, target), link)
                    continue
                if version_spec.startswith(dep_name + "@"):
                    virtual = virtual_name(version_spec)
                else:
                    virtual = virtual_name("%s@%s" % (dep_name, version_spec))
                target = virtual_store / virtual / "node_modules" / dep_name
                if not target.exists():
                    fail("no virtual package for %s %s" % (dep_name, version_spec))
                make_symlink(link_relative(link, target), link)

    (virtual_store / "lock.yaml").write_text(lock_path.read_text(encoding="utf-8"), encoding="utf-8")
    (node_modules / ".modules.yaml").write_text(
        "hoistPattern:\n  - '*'\n"
        "layoutVersion: 5\n"
        "nodeLinker: isolated\n"
        "packageManager: pnpm@%s\n"
        "pendingBuilds:\n%s"
        "storeDir: %s\n" % (
            version,
            "".join("  - %s\n" % name for name in pending) or "  []\n",
            store / "v10",
        ),
        encoding="utf-8",
    )
    (node_modules / ".pnpm-workspace-state-v1.json").write_text(
        json.dumps({
            "lastValidatedTimestamp": 0,
            "projects": {str((root / rel).resolve()): {"name": m.get("name", "")}
                         for rel, m in workspace_packages(root)},
            "settings": {"nodeLinker": "isolated"},
        }, indent=2) + "\n",
        encoding="utf-8",
    )
    sys.stdout.write("Done in fake-pnpm (deterministic stand-in, not real pnpm)\n")
    return 0


def cmd_rebuild(argv, cwd):
    if argv != ["--pending"]:
        fail("fake-pnpm rebuild supports only --pending", 2)
    root = Path(cwd).resolve()
    modules = root / "node_modules" / ".modules.yaml"
    if not modules.is_file():
        fail("no node_modules/.modules.yaml; run install first")
    doc = parse_yaml_subset(modules.read_text(encoding="utf-8"))
    pending = doc.get("pendingBuilds") or []
    if isinstance(pending, str):
        pending = [pending]
    lock = parse_yaml_subset((root / "pnpm-lock.yaml").read_text(encoding="utf-8"))
    root_manifest = read_json(root / "package.json")
    only_built = (root_manifest.get("pnpm") or {}).get("onlyBuiltDependencies")
    only_built = set(only_built) if isinstance(only_built, list) else None
    built = []
    entries, _ = resolve_lock(root, lock)
    for key in sorted(entries):
        entry = entries[key]
        if entry["name"] not in pending:
            continue
        pkg_dir = root / "node_modules" / ".pnpm" / entry["virtual"] / "node_modules" / entry["name"]
        manifest = read_json(pkg_dir / "package.json")
        if run_scripts(pkg_dir, manifest, only_built):
            built.append(entry["name"])
    sys.stdout.write("rebuilt: %s\n" % ", ".join(built))
    return 0


def main(argv):
    cwd = os.getcwd()
    log_invocation(argv, cwd)
    if not argv:
        fail("usage: pnpm <install|rebuild|--version>", 2)
    if argv[0] in ("--version", "-v", "version"):
        print(os.environ.get("HOST102_FAKE_PNPM_VERSION", DEFAULT_VERSION))
        return 0
    if argv[0] == "install":
        return cmd_install(argv[1:], cwd)
    if argv[0] == "rebuild":
        return cmd_rebuild(argv[1:], cwd)
    fail("unsupported command %r" % argv[0], 2)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
