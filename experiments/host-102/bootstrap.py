#!/usr/bin/env python3
"""P1-1 (#102): avoid redundant frontend submodule bootstrap.

Four small, composable commands, standard library only, offline:

  select   initialize only the named submodule paths at their recorded gitlink; verify HEAD
           against the gitlink, report local uncommitted edits, and stop on conflicting edits
  key      compute the reuse key from submodule content (including dirty inputs), lockfile,
           workspace manifests, patches, Node ABI, package manager version, OS/arch/libc,
           build flags and relevant environment; a missing input is a miss; secret-like
           environment values never enter the key or the logs
  install  select + key + cache lookup + pinned frozen offline install + atomic cache publish
           + checkout-local materialization (symlinks, hardlinks from the shared content store,
           copies of lifecycle outputs and writable packages)
  backend  record that a backend-only task needs no frontend bootstrap: it initializes no
           submodule and writes no store or cache

See experiments/host-102/README.md for the design mapping, the real-pnpm comparison and the
limits of the deterministic stand-in used by the offline tests.
"""

from __future__ import annotations

import argparse
import fcntl
import hashlib
import json
import os
import platform
import re
import secrets
import shutil
import stat
import subprocess
import sys
import time
from pathlib import Path

EXIT_OK = 0
EXIT_ERROR = 1
EXIT_CONFLICT = 2

KEY_SCHEMA = "harness.host102.key/v1"
ARTIFACT_SCHEMA = "harness.host102.artifact/v1"
SECRET_NAME = re.compile(r"(token|secret|passw|password|credential|private|auth|cookie|api[-_]?key)", re.I)
KEY_ENV_NAMES = {
    "NODE_OPTIONS", "NODE_ENV", "CFLAGS", "CXXFLAGS", "LDFLAGS", "CPPFLAGS", "PKG_CONFIG_PATH",
}
KEY_ENV_PREFIXES = ("npm_config_",)
SCRIPT_KEYS = ("preinstall", "install", "postinstall")


# --- small helpers ----------------------------------------------------------------------------

def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha512_hex(data):
    return hashlib.sha512(data).hexdigest()


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")


def note(message):
    sys.stderr.write("host102: %s\n" % message)


def emit(payload, as_json):
    if as_json:
        sys.stdout.write(json.dumps(payload, sort_keys=True) + "\n")
    else:
        for key in sorted(payload):
            value = payload[key]
            if isinstance(value, (dict, list)):
                value = json.dumps(value, sort_keys=True)
            sys.stdout.write("%s: %s\n" % (key, value))
    return EXIT_OK


# --- git --------------------------------------------------------------------------------------

class GitError(RuntimeError):
    pass


def git_env():
    env = dict(os.environ)
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env.setdefault("GIT_CONFIG_GLOBAL", os.devnull)
    env.setdefault("GIT_TERMINAL_PROMPT", "0")
    return env


def git(repo, *args, check=True):
    command = ["git", "-C", str(repo), "-c", "protocol.file.allow=always",
               "-c", "advice.detachedHead=false", *args]
    proc = subprocess.run(command, env=git_env(), capture_output=True, text=True)
    if check and proc.returncode != 0:
        raise GitError("git %s failed (%d): %s" % (" ".join(args), proc.returncode,
                                                   proc.stderr.strip()))
    return proc


def gitlink(repo, path):
    """The commit a superproject HEAD records for `path`, or None when it is not a gitlink."""
    proc = git(repo, "ls-tree", "HEAD", "--", path, check=False)
    if proc.returncode != 0:
        return None
    for line in proc.stdout.splitlines():
        meta, _, name = line.partition("\t")
        parts = meta.split()
        if len(parts) == 3 and parts[0] == "160000" and parts[1] == "commit" and name == path:
            return parts[2]
    return None


def dirty_entries(path):
    """Uncommitted changes inside a working tree, with content hashes (never raw content)."""
    proc = git(path, "status", "--porcelain=v1", "-z", "--untracked-files=all")
    parts = proc.stdout.split("\0")
    entries = []
    index = 0
    while index < len(parts):
        item = parts[index]
        index += 1
        if not item:
            continue
        status = item[:2]
        rel = item[3:]
        original = None
        if status and status[0] in "RC":
            if index < len(parts):
                original = parts[index]
                index += 1
        full = path / rel
        if full.is_symlink():
            target = os.readlink(full)
            entry = {"path": rel, "status": status, "kind": "symlink", "target": target,
                     "sha256": sha256_bytes(target.encode("utf-8"))}
        elif full.is_file():
            entry = {"path": rel, "status": status, "kind": "file", "sha256": sha256_file(full)}
        elif full.exists():
            entry = {"path": rel, "status": status, "kind": "other"}
        else:
            entry = {"path": rel, "status": status, "kind": "deleted"}
        if original is not None:
            entry["original"] = original
        entries.append(entry)
    entries.sort(key=lambda row: row["path"])
    return entries


def submodule_state(repo, path):
    full = repo / path
    if not (full / ".git").exists():
        return {"initialized": False, "dirty": False, "dirty_files": []}
    head = git(full, "rev-parse", "HEAD").stdout.strip()
    dirty = dirty_entries(full)
    return {"initialized": True, "head": head, "dirty": bool(dirty), "dirty_files": dirty}


# --- select -----------------------------------------------------------------------------------

def select_one(repo, path):
    link = gitlink(repo, path)
    if link is None:
        return {"path": path, "status": "error",
                "reason": "HEAD has no gitlink (mode 160000) for %s" % path}
    state = submodule_state(repo, path)
    if not state["initialized"]:
        proc = git(repo, "submodule", "update", "--init", "--", path, check=False)
        if proc.returncode != 0:
            return {"path": path, "status": "error", "gitlink": link,
                    "reason": "submodule update --init failed: %s" % proc.stderr.strip()}
        state = submodule_state(repo, path)
        if not state["initialized"] or state["head"] != link:
            return {"path": path, "status": "error", "gitlink": link,
                    "head": state.get("head"),
                    "reason": "initialized submodule HEAD does not match the recorded gitlink"}
        return {"path": path, "status": "initialized", "gitlink": link, "head": state["head"],
                "dirty": state["dirty"], "dirty_files": state["dirty_files"]}
    if state["head"] == link:
        return {"path": path, "status": "ok", "gitlink": link, "head": state["head"],
                "dirty": state["dirty"], "dirty_files": state["dirty_files"]}
    if state["dirty"]:
        return {
            "path": path, "status": "conflict", "gitlink": link, "head": state["head"],
            "dirty": True, "dirty_files": state["dirty_files"],
            "reason": ("local edits in %s conflict with moving from %s to the recorded gitlink %s: "
                       "commit, stash or remove them first"
                       % (path, state["head"][:12], link[:12])),
        }
    proc = git(repo, "submodule", "update", "--", path, check=False)
    if proc.returncode != 0:
        return {"path": path, "status": "error", "gitlink": link, "head": state["head"],
                "reason": "submodule update failed: %s" % proc.stderr.strip()}
    after = submodule_state(repo, path)
    if after["head"] != link:
        return {"path": path, "status": "error", "gitlink": link, "head": after.get("head"),
                "reason": "submodule HEAD still does not match the recorded gitlink"}
    return {"path": path, "status": "updated", "gitlink": link, "head": after["head"],
            "dirty": after["dirty"], "dirty_files": after["dirty_files"]}


def do_select(repo, paths):
    results = [select_one(repo, path) for path in paths]
    ok = all(row["status"] not in ("conflict", "error") for row in results)
    return {"ok": ok, "results": results}


def cmd_select(args):
    repo = Path(args.repo).resolve()
    payload = do_select(repo, args.path)
    emit(payload, args.json)
    return EXIT_OK if payload["ok"] else EXIT_CONFLICT


# --- workspace discovery ----------------------------------------------------------------------

def yaml_list_section(text, key):
    """Reads a `key:` block list from a small YAML subset (pnpm-workspace.yaml packages)."""
    items = []
    active = False
    for raw in text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        line = raw.strip()
        if indent == 0:
            active = line == key + ":"
            continue
        if active and line.startswith("- "):
            items.append(line[2:].strip().strip("'\""))
    return items


def yaml_mapping_section(text, key):
    """Reads a `key:` mapping of `name: scalar` (or `name:` with a nested `path:`) from YAML."""
    result = {}
    active = False
    current = None
    for raw in text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        line = raw.strip()
        if indent == 0:
            active = line == key + ":"
            current = None
            continue
        if not active:
            continue
        if current is None and ": " in line:
            name, value = line.split(": ", 1)
            result[name.strip().strip("'\"")] = value.strip().strip("'\"")
        elif line.endswith(":") and ": " not in line:
            current = line[:-1].strip().strip("'\"")
            result[current] = {}
        elif current is not None and ": " in line:
            field, value = line.split(": ", 1)
            result[current][field.strip()] = value.strip().strip("'\"")
    return result


def workspace_importers(root):
    """Returns (relative dirs, missing list) for the root and every workspace package."""
    missing = []
    root_manifest = root / "package.json"
    if not root_manifest.is_file():
        return [], ["package_manifest"]
    dirs = ["."]
    ws = root / "pnpm-workspace.yaml"
    if ws.is_file():
        for pattern in yaml_list_section(ws.read_text(encoding="utf-8"), "packages"):
            if pattern.endswith("/*"):
                base = root / pattern[:-2]
                if not base.is_dir():
                    continue
                for child in sorted(base.iterdir()):
                    if child.is_dir() and (child / "package.json").is_file():
                        dirs.append(child.relative_to(root).as_posix())
            else:
                if not (root / pattern / "package.json").is_file():
                    missing.append("workspace_manifest:%s/package.json" % pattern)
                else:
                    dirs.append(Path(pattern).as_posix())
    return sorted(set(dirs)), missing


# --- reuse key --------------------------------------------------------------------------------

def platform_info(os_override=None, arch_override=None, libc_override=None):
    system = (os_override or platform.system().lower())
    machine = (arch_override or platform.machine().lower())
    libc = libc_override
    if libc is None:
        if system == "darwin":
            libc = "none"
        elif system == "linux":
            name, version = platform.libc_ver()
            if not name:
                try:
                    proc = subprocess.run(["ldd", "--version"], capture_output=True, text=True)
                except OSError:
                    proc = None
                first = (proc.stdout or proc.stderr).splitlines()[:1] if proc else []
                if first and "glibc" in first[0].lower():
                    match = re.search(r"(\d+\.\d+)$", first[0].strip())
                    libc = "glibc" + (match.group(1) if match else "")
            else:
                libc = name + version
        else:
            libc = None
    return system, machine, libc


def node_abi(override=None):
    if override:
        return override
    try:
        proc = subprocess.run(["node", "-p", "process.versions.modules"],
                              capture_output=True, text=True)
    except OSError:
        return None
    if proc.returncode != 0 or not proc.stdout.strip():
        return None
    return proc.stdout.strip()


def package_manager_info(root, pnpm):
    """Returns (pinned, actual, missing, error, detail)."""
    manifest_path = root / "package.json"
    if not manifest_path.is_file():
        return None, None, "package_manager", None, None
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except ValueError as error:
        return None, None, None, "bad_package_json", str(error)
    pinned_raw = manifest.get("packageManager") or ""
    match = re.match(r"^pnpm@([0-9][0-9A-Za-z.+-]*)", pinned_raw)
    if not match:
        return None, None, "package_manager", None, None
    pinned = match.group(1).split("+")[0]
    try:
        proc = subprocess.run([pnpm, "--version"], capture_output=True, text=True)
    except OSError:
        return pinned, None, "package_manager_version", None, None
    if proc.returncode != 0 or not proc.stdout.strip():
        return pinned, None, "package_manager_version", None, None
    actual = proc.stdout.strip()
    if actual != pinned:
        return pinned, actual, None, "package_manager_mismatch", (
            "packageManager pins pnpm@%s but %s reports %s" % (pinned, pnpm, actual))
    return pinned, actual, None, None, None


def patch_files(root):
    """Referenced patch files plus everything under patches/ (sorted relative paths)."""
    found = set()
    manifest_path = root / "package.json"
    if manifest_path.is_file():
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except ValueError:
            manifest = {}
        patched = ((manifest.get("pnpm") or {}).get("patchedDependencies")) or {}
        if isinstance(patched, dict):
            for value in patched.values():
                if isinstance(value, str):
                    found.add(value)
                elif isinstance(value, dict) and value.get("path"):
                    found.add(value["path"])
    ws = root / "pnpm-workspace.yaml"
    if ws.is_file():
        section = yaml_mapping_section(ws.read_text(encoding="utf-8"), "patchedDependencies")
        for value in section.values():
            if isinstance(value, str):
                found.add(value)
            elif isinstance(value, dict) and value.get("path"):
                found.add(value["path"])
    patches_dir = root / "patches"
    if patches_dir.is_dir():
        for path in sorted(patches_dir.rglob("*")):
            if path.is_file():
                found.add(path.relative_to(root).as_posix())
    return sorted(found)


def relevant_env():
    included = []
    excluded = []
    for name in sorted(os.environ):
        if SECRET_NAME.search(name):
            excluded.append({"name": name, "reason": "secret-like"})
            continue
        relevant = name in KEY_ENV_NAMES or name.startswith(KEY_ENV_PREFIXES)
        if not relevant:
            continue
        included.append({"name": name, "sha256": sha256_bytes(os.environ[name].encode("utf-8"))})
    return included, excluded


def compute_key(repo, path, pnpm, node_abi_override=None, build_flags=None,
                os_override=None, arch_override=None, libc_override=None):
    missing = []
    root = repo / path
    link = gitlink(repo, path)
    state = submodule_state(repo, path)
    if not state["initialized"]:
        missing.append("submodule")
        head = tree = None
        dirty = False
        dirty_files = []
    else:
        head = state["head"]
        tree = git(root, "rev-parse", "HEAD^{tree}").stdout.strip()
        dirty = state["dirty"]
        dirty_files = state["dirty_files"]
    dirty_sha = sha256_bytes(canonical(dirty_files)) if dirty else None

    lockfile_sha = None
    lock_path = root / "pnpm-lock.yaml"
    if lock_path.is_file():
        lockfile_sha = sha256_file(lock_path)
    else:
        missing.append("lockfile")

    manifests = []
    importers, manifest_missing = workspace_importers(root) if state["initialized"] else ([], [])
    missing.extend(manifest_missing)
    if state["initialized"]:
        for rel in importers:
            manifest = (root / rel / "package.json") if rel != "." else (root / "package.json")
            manifests.append({"path": (rel + "/package.json") if rel != "." else "package.json",
                              "sha256": sha256_file(manifest)})
        ws = root / "pnpm-workspace.yaml"
        if ws.is_file():
            manifests.append({"path": "pnpm-workspace.yaml", "sha256": sha256_file(ws)})
        manifests.sort(key=lambda row: row["path"])

    patches = []
    if state["initialized"]:
        for rel in patch_files(root):
            full = root / rel
            if full.is_file():
                patches.append({"path": rel, "sha256": sha256_file(full)})
            else:
                missing.append("patch:%s" % rel)

    abi = node_abi(node_abi_override)
    if abi is None:
        missing.append("node_abi")

    system, machine, libc = platform_info(os_override, arch_override, libc_override)
    if libc is None:
        missing.append("libc")

    pinned, actual, pm_missing, pm_error, pm_detail = (None, None, None, None, None)
    if state["initialized"]:
        pinned, actual, pm_missing, pm_error, pm_detail = package_manager_info(root, pnpm)
        if pm_missing:
            missing.append(pm_missing)

    flags = []
    for item in (build_flags or []):
        if "=" in item:
            name, value = item.split("=", 1)
        else:
            name, value = item, ""
        flags.append({"name": name, "sha256": sha256_bytes(value.encode("utf-8"))})
    flags.sort(key=lambda row: row["name"])

    env_included, env_excluded = relevant_env()

    material = {
        "schema": KEY_SCHEMA,
        "submodule_path": path,
        "gitlink": link,
        "submodule_head": head,
        "submodule_tree": tree,
        "dirty": dirty,
        "dirty_sha256": dirty_sha,
        "dirty_files": [
            {k: row[k] for k in ("path", "status", "kind", "sha256", "target", "original") if k in row}
            for row in dirty_files
        ],
        "lockfile_sha256": lockfile_sha,
        "manifests": manifests,
        "patches": patches,
        "node_abi": abi,
        "package_manager": {"pinned": ("pnpm@" + pinned) if pinned else None, "version": actual},
        "platform": {"os": system, "arch": machine, "libc": libc},
        "build_flags": flags,
        "env": env_included,
    }
    if pm_error:
        return {"ok": False, "key": None, "missing": missing, "material": material,
                "excluded_env": env_excluded, "error": pm_error, "detail": pm_detail}
    if missing:
        return {"ok": False, "key": None, "missing": missing, "material": material,
                "excluded_env": env_excluded, "error": "missing_inputs",
                "detail": "missing: " + ", ".join(missing)}
    key = sha256_bytes(canonical(material))
    return {"ok": True, "key": key, "missing": [], "material": material,
            "excluded_env": env_excluded, "error": None, "detail": None}


def cmd_key(args):
    repo = Path(args.repo).resolve()
    pnpm = args.pnpm or "pnpm"
    info = compute_key(repo, args.path, pnpm, args.node_abi, args.build_flag,
                       args.os, args.arch, args.libc)
    payload = {
        "ok": info["ok"], "key": info["key"], "missing": info["missing"],
        "error": info["error"], "detail": info["detail"], "inputs": info["material"],
        "excluded_env": info.get("excluded_env", []),
    }
    emit(payload, args.json)
    return EXIT_OK if info["ok"] else EXIT_ERROR


# --- shared content store and artifact cache --------------------------------------------------

def store_root(store):
    return Path(store) / "v10"


def store_file_path(store, digest_hex):
    return store_root(store) / "files" / digest_hex[:2] / digest_hex[2:]


def cache_lookup(cache, key, store):
    final = Path(cache) / key
    marker = final / "complete"
    if not marker.is_file():
        return None, ("incomplete_entry" if final.exists() else "absent")
    try:
        if marker.read_text(encoding="utf-8").strip() != key:
            return None, "complete_marker_mismatch"
        manifest = json.loads((final / "manifest.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None, "bad_manifest"
    if manifest.get("schema") != ARTIFACT_SCHEMA or manifest.get("key") != key:
        return None, "manifest_key_mismatch"
    for entry in manifest.get("entries", []):
        if entry["type"] in ("store", "store-copy") and not store_file_path(store, entry["sha512"]).is_file():
            return None, "store_missing_content"
    return (manifest, final), None


def key_lock(cache, key):
    locks = Path(cache) / "locks"
    locks.mkdir(parents=True, exist_ok=True)
    path = locks / (key + ".lock")
    handle = os.open(str(path), os.O_CREAT | os.O_RDWR, 0o644)
    fcntl.flock(handle, fcntl.LOCK_EX)
    return handle


def key_unlock(handle):
    try:
        fcntl.flock(handle, fcntl.LOCK_UN)
    finally:
        os.close(handle)


def virtual_of(relp):
    marker = "node_modules/.pnpm/"
    index = relp.find(marker)
    if index < 0:
        return None
    rest = relp[index + len(marker):]
    if rest.startswith("node_modules/"):
        return None
    parts = rest.split("/")
    if len(parts) < 3 or parts[1] != "node_modules":
        return None
    return parts[0]


def package_is_writable(root, virtual, cache):
    if virtual in cache:
        return cache[virtual]
    writable = "_patch_hash=" in virtual
    if not writable:
        pkg_root = root / "node_modules" / ".pnpm" / virtual / "node_modules"
        candidates = list(pkg_root.glob("*/package.json")) + list(pkg_root.glob("@*/*/package.json"))
        for manifest_path in candidates:
            try:
                manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            scripts = manifest.get("scripts") or {}
            if any(key in scripts for key in SCRIPT_KEYS):
                writable = True
                break
    cache[virtual] = writable
    return writable


def collect_artifact(root, importers, store, key, key_material):
    entries = []
    blobs = {}
    writable_cache = {}
    for rel in importers:
        base = root if rel == "." else root / rel
        nm = base / "node_modules"
        if not nm.exists():
            continue
        for dirpath, dirnames, filenames in os.walk(nm, followlinks=False):
            kept = []
            for name in dirnames:
                full = os.path.join(dirpath, name)
                if os.path.islink(full):
                    relp = os.path.relpath(full, root).replace(os.sep, "/")
                    entries.append({"path": relp, "type": "symlink", "target": os.readlink(full)})
                else:
                    kept.append(name)
            dirnames[:] = kept
            for name in filenames:
                full = os.path.join(dirpath, name)
                relp = os.path.relpath(full, root).replace(os.sep, "/")
                if os.path.islink(full):
                    entries.append({"path": relp, "type": "symlink", "target": os.readlink(full)})
                    continue
                st = os.lstat(full)
                if not stat.S_ISREG(st.st_mode):
                    continue
                data = Path(full).read_bytes()
                digest = sha512_hex(data)
                sha = sha256_bytes(data)
                mode = stat.S_IMODE(st.st_mode)
                virtual = virtual_of(relp)
                writable = package_is_writable(root, virtual, writable_cache) if virtual else True
                if store_file_path(store, digest).is_file():
                    # The shared content store already holds these exact bytes. Non-writable
                    # packages hardlink; writable packages (patched, lifecycle scripts) copy from
                    # the store into the checkout so local mutation can never reach the store.
                    kind = "store-copy" if writable else "store"
                    entries.append({"path": relp, "type": kind, "sha512": digest,
                                    "sha256": sha, "mode": mode, "size": len(data)})
                else:
                    blobs[sha] = full
                    entries.append({"path": relp, "type": "blob", "sha256": sha,
                                    "mode": mode, "size": len(data)})
    entries.sort(key=lambda row: row["path"])
    manifest = {
        "schema": ARTIFACT_SCHEMA,
        "key": key,
        "root": str(root),
        "importers": importers,
        "entries": entries,
    }
    return manifest, blobs, key_material


def publish_artifact(cache, key, manifest, blobs, key_material):
    cache = Path(cache)
    tmp_root = cache / ".tmp"
    tmp_root.mkdir(parents=True, exist_ok=True)
    tmp = tmp_root / ("%s.%d.%s" % (key, os.getpid(), secrets.token_hex(4)))
    tmp.mkdir(parents=True)
    (tmp / "blobs").mkdir()
    for sha, source in blobs.items():
        shutil.copyfile(source, tmp / "blobs" / sha)
    (tmp / "manifest.json").write_text(json.dumps(manifest, sort_keys=True, indent=1) + "\n",
                                       encoding="utf-8")
    (tmp / "key.json").write_text(json.dumps(key_material, sort_keys=True, indent=1) + "\n",
                                  encoding="utf-8")
    (tmp / "complete").write_text(key, encoding="utf-8")
    final = cache / key
    if final.exists():
        shutil.rmtree(tmp, ignore_errors=True)
        return False
    os.rename(tmp, final)
    return True


def materialize(root, manifest, cache, store):
    for entry in manifest["entries"]:
        if entry["type"] in ("store", "store-copy") and not store_file_path(store, entry["sha512"]).is_file():
            return False, "store_missing_content"
    for rel in manifest["importers"]:
        nm = (root if rel == "." else root / rel) / "node_modules"
        if nm.is_symlink() or nm.is_file():
            nm.unlink()
        elif nm.is_dir():
            shutil.rmtree(nm)
    source_root = manifest.get("root", "")
    blob_dir = Path(cache) / manifest["key"] / "blobs"
    for entry in manifest["entries"]:
        full = root / entry["path"]
        full.parent.mkdir(parents=True, exist_ok=True)
        if entry["type"] == "symlink":
            if full.exists() or full.is_symlink():
                full.unlink()
            os.symlink(entry["target"], full)
        elif entry["type"] in ("store", "store-copy"):
            source = store_file_path(store, entry["sha512"])
            if full.exists() or full.is_symlink():
                full.unlink()
            if entry["type"] == "store":
                try:
                    os.link(source, full)
                except OSError:
                    shutil.copyfile(source, full)
            else:
                # Writable package content: copy, never link, so local writes stay local.
                shutil.copyfile(source, full)
                os.chmod(full, entry["mode"])
        else:
            data = (blob_dir / entry["sha256"]).read_bytes()
            if source_root and entry["path"].endswith(".pnpm-workspace-state-v1.json"):
                data = data.replace(source_root.encode("utf-8"), str(root).encode("utf-8"))
            if full.exists() or full.is_symlink():
                full.unlink()
            full.write_bytes(data)
            os.chmod(full, entry["mode"])
    # Verify every entry exists and every symlink resolves inside this checkout.
    for entry in manifest["entries"]:
        full = root / entry["path"]
        if entry["type"] == "symlink":
            if not full.is_symlink():
                return False, "symlink_missing:" + entry["path"]
            resolved = os.path.realpath(full)
            if not os.path.exists(resolved):
                return False, "dangling_symlink:" + entry["path"]
            if os.path.commonpath([resolved, os.path.realpath(root)]) != os.path.realpath(root):
                return False, "symlink_escapes_checkout:" + entry["path"]
        elif not full.is_file():
            return False, "file_missing:" + entry["path"]
    return True, None


# --- install ----------------------------------------------------------------------------------

def run_pnpm_install(root, pnpm, store, import_method):
    command = [pnpm, "install", "--frozen-lockfile", "--offline", "--store-dir", str(store),
               "--package-import-method", import_method, "--config.side-effects-cache=false"]
    env = dict(os.environ)
    env["CI"] = "1"
    env["NO_COLOR"] = "1"
    return subprocess.run(command, cwd=str(root), env=env, capture_output=True, text=True)


def choose_import_method(root, store):
    try:
        if os.stat(store).st_dev == os.stat(root).st_dev:
            return "hardlink"
    except OSError:
        pass
    return "copy"


def count_entries(manifest):
    counts = {"files": 0, "symlinks": 0, "store": 0, "blobs": 0}
    for entry in manifest["entries"]:
        if entry["type"] == "symlink":
            counts["symlinks"] += 1
        else:
            counts["files"] += 1
            if entry["type"] in ("store", "store-copy"):
                counts["store"] += 1
            else:
                counts["blobs"] += 1
    return counts


def cmd_install(args):
    started = time.monotonic()
    repo = Path(args.repo).resolve()
    path = args.path
    pnpm = args.pnpm or "pnpm"
    select_result = do_select(repo, [path])
    if not select_result["ok"]:
        payload = {"ok": False, "error": "select_conflict", "path": path,
                   "select": select_result, "elapsed_ms": round((time.monotonic() - started) * 1000, 1)}
        emit(payload, args.json)
        return EXIT_CONFLICT
    root = repo / path
    store = Path(args.store).resolve()
    cache = Path(args.cache).resolve()
    store.mkdir(parents=True, exist_ok=True)
    cache.mkdir(parents=True, exist_ok=True)
    import_method = choose_import_method(root, store)

    key_info = compute_key(repo, path, pnpm, args.node_abi, args.build_flag,
                           args.os, args.arch, args.libc)
    base = {
        "path": path, "select": select_result["results"][0],
        "key": key_info["key"], "key_ok": key_info["ok"], "missing": key_info["missing"],
        "import_method": import_method,
    }
    if key_info["error"] == "package_manager_mismatch":
        payload = dict(base, ok=False, error="package_manager_mismatch",
                       detail=key_info["detail"],
                       elapsed_ms=round((time.monotonic() - started) * 1000, 1))
        emit(payload, args.json)
        return EXIT_ERROR

    key = key_info["key"] if key_info["ok"] else None
    if key:
        hit, reason = cache_lookup(cache, key, store)
        if hit:
            manifest, final = hit
            ok, why = materialize(root, manifest, cache, store)
            if ok:
                payload = dict(base, ok=True, cache="hit", cache_reason=None,
                               verified=True, materialized=count_entries(manifest),
                               pnpm={"invoked": False},
                               elapsed_ms=round((time.monotonic() - started) * 1000, 1))
                emit(payload, args.json)
                return EXIT_OK
            note("cache entry %s is not materializable (%s); reinstalling" % (key[:12], why))
        handle = key_lock(cache, key)
        try:
            tmp_root = cache / ".tmp"
            if tmp_root.is_dir():
                for stale in tmp_root.glob(key + ".*"):
                    shutil.rmtree(stale, ignore_errors=True)
            hit, reason = cache_lookup(cache, key, store)
            if hit:
                manifest, final = hit
                ok, why = materialize(root, manifest, cache, store)
                if ok:
                    payload = dict(base, ok=True, cache="hit", cache_reason=None,
                                   verified=True, materialized=count_entries(manifest),
                                   pnpm={"invoked": False},
                                   elapsed_ms=round((time.monotonic() - started) * 1000, 1))
                    emit(payload, args.json)
                    return EXIT_OK
            final = cache / key
            if final.exists():
                shutil.rmtree(final, ignore_errors=True)
            proc = run_pnpm_install(root, pnpm, store, import_method)
            if proc.returncode != 0:
                payload = dict(base, ok=False, error="install_failed",
                               exit_code=proc.returncode,
                               detail=(proc.stderr or proc.stdout).strip()[-2000:],
                               cache="miss-unpublished",
                               elapsed_ms=round((time.monotonic() - started) * 1000, 1))
                emit(payload, args.json)
                return EXIT_ERROR
            importers, _ = workspace_importers(root)
            manifest, blobs, material = collect_artifact(root, importers, store, key,
                                                         key_info["material"])
            published = publish_artifact(cache, key, manifest, blobs, material)
            payload = dict(base, ok=True, cache="miss-published" if published else "miss-raced",
                           cache_reason=None, verified=True,
                           materialized=count_entries(manifest),
                           pnpm={"invoked": True, "version": key_info["material"]["package_manager"]["version"]},
                           elapsed_ms=round((time.monotonic() - started) * 1000, 1))
            emit(payload, args.json)
            return EXIT_OK
        finally:
            key_unlock(handle)
    proc = run_pnpm_install(root, pnpm, store, import_method)
    if proc.returncode != 0:
        payload = dict(base, ok=False, error="install_failed", exit_code=proc.returncode,
                       detail=(proc.stderr or proc.stdout).strip()[-2000:],
                       cache="disabled-missing-inputs",
                       elapsed_ms=round((time.monotonic() - started) * 1000, 1))
        emit(payload, args.json)
        return EXIT_ERROR
    importers, _ = workspace_importers(root)
    payload = dict(base, ok=True, cache="disabled-missing-inputs",
                   cache_reason="missing inputs: " + ", ".join(key_info["missing"]),
                   verified=True, pnpm={"invoked": True},
                   elapsed_ms=round((time.monotonic() - started) * 1000, 1))
    emit(payload, args.json)
    return EXIT_OK


# --- backend-only -----------------------------------------------------------------------------

def cmd_backend(args):
    started = time.monotonic()
    repo = Path(args.repo).resolve()
    submodules = []
    if (repo / ".gitmodules").is_file():
        proc = git(repo, "submodule", "status", check=False)
        for line in proc.stdout.splitlines():
            if not line.strip():
                continue
            marker = line[0]
            rest = line[1:].split()
            path = rest[1] if len(rest) > 1 else rest[0]
            submodules.append({"path": path, "initialized": marker != "-"})
    initialized = [row["path"] for row in submodules if row["initialized"]]
    check = None
    if args.check:
        proc = subprocess.run(["sh", "-c", args.check], cwd=str(repo), capture_output=True, text=True)
        check = {"exit_code": proc.returncode, "stdout": proc.stdout.strip(),
                 "stderr": proc.stderr.strip()}
    payload = {
        "ok": check is None or check["exit_code"] == 0,
        "kind": "backend",
        "frontend_bootstrap": False,
        "submodules": submodules,
        "initialized_submodules": initialized,
        "check": check,
        "elapsed_ms": round((time.monotonic() - started) * 1000, 1),
    }
    emit(payload, args.json)
    return EXIT_OK if payload["ok"] else EXIT_ERROR


# --- argument parsing -------------------------------------------------------------------------

def build_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    select = sub.add_parser("select", help="initialize named submodule paths at their gitlink")
    select.add_argument("--repo", required=True)
    select.add_argument("--path", action="append", required=True)
    select.add_argument("--json", action="store_true")
    select.set_defaults(func=cmd_select)

    key = sub.add_parser("key", help="compute the reuse key for one submodule path")
    key.add_argument("--repo", required=True)
    key.add_argument("--path", required=True)
    key.add_argument("--pnpm", default=None)
    key.add_argument("--node-abi", default=None)
    key.add_argument("--build-flag", action="append", default=[])
    key.add_argument("--os", default=None)
    key.add_argument("--arch", default=None)
    key.add_argument("--libc", default=None)
    key.add_argument("--json", action="store_true")
    key.set_defaults(func=cmd_key)

    install = sub.add_parser("install", help="select, key, reuse or install, and link one checkout")
    install.add_argument("--repo", required=True)
    install.add_argument("--path", required=True)
    install.add_argument("--store", required=True)
    install.add_argument("--cache", required=True)
    install.add_argument("--pnpm", default=None)
    install.add_argument("--node-abi", default=None)
    install.add_argument("--build-flag", action="append", default=[])
    install.add_argument("--os", default=None)
    install.add_argument("--arch", default=None)
    install.add_argument("--libc", default=None)
    install.add_argument("--json", action="store_true")
    install.set_defaults(func=cmd_install)

    backend = sub.add_parser("backend", help="a backend-only task: no frontend bootstrap")
    backend.add_argument("--repo", required=True)
    backend.add_argument("--check", default=None)
    backend.add_argument("--json", action="store_true")
    backend.set_defaults(func=cmd_backend)

    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
