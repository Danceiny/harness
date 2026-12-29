#!/usr/bin/env python3
"""Local, offline fixture for P1-1 (#102): a superproject with two frontend submodules.

Everything is synthetic and local: bare Git repositories under `remotes/` are reached through
`file://` URLs with `protocol.file.allow=always`, npm packages are deterministic `.tgz` files in
`vendor/`, and `pnpm-lock.yaml` (lockfileVersion 9.0) is written with the exact sha512 integrity
of those tarballs and the exact sha256 patch hashes real pnpm 10.15.1 expects. No registry, no
network, no real home directory.

Layout produced under `root`:

  remotes/web.git            bare repo, two revisions (v1: local-dep@1.0.0, v2: local-dep@2.0.0)
  remotes/admin.git          bare repo, a second submodule that selective initialization must skip
  super/                     the superproject: rev A pins web@v1 + admin@v1, rev B pins v2
  home/                      a throwaway HOME for git/pnpm
"""

from __future__ import annotations

import base64
import gzip
import hashlib
import io
import json
import os
import shutil
import subprocess
import tarfile
from pathlib import Path

GIT_ENV = {
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_AUTHOR_NAME": "host102-fixture",
    "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
    "GIT_COMMITTER_NAME": "host102-fixture",
    "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
    "LC_ALL": "C",
}


def git(repo, *args, env=None, check=True):
    merged = dict(os.environ)
    merged.update(GIT_ENV)
    if env:
        merged.update(env)
    proc = subprocess.run(
        ["git", "-C", str(repo), "-c", "protocol.file.allow=always",
         "-c", "advice.detachedHead=false", *args],
        env=merged, capture_output=True, text=True,
    )
    if check and proc.returncode != 0:
        raise RuntimeError("git %s failed in %s: %s" % (" ".join(args), repo, proc.stderr.strip()))
    return proc


def make_tarball(path, files):
    """Writes a deterministic `.tgz` with `package/` prefix; returns `sha512-<base64>`."""
    raw = io.BytesIO()
    with gzip.GzipFile(fileobj=raw, mode="wb", mtime=0) as gz:
        with tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tar:
            for rel, content in sorted(files.items()):
                data = content.encode("utf-8") if isinstance(content, str) else content
                info = tarfile.TarInfo("package/" + rel)
                info.size = len(data)
                info.mtime = 0
                info.mode = 0o644
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                tar.addfile(info, io.BytesIO(data))
    payload = raw.getvalue()
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(payload)
    return "sha512-" + base64.b64encode(hashlib.sha512(payload).digest()).decode("ascii")


def package_files(name, version, extra=None, files=None):
    manifest = {"name": name, "version": version, "main": "index.js"}
    if extra:
        manifest.update(extra)
    result = {
        "package.json": json.dumps(manifest, indent=2) + "\n",
        "index.js": "module.exports = %r;\n" % (name + "@" + version),
    }
    if files:
        result.update(files)
    return result


NATIVE_BUILD = """set -e
mkdir -p build
if [ "${HOST102_FAIL_POSTINSTALL:-0}" = "1" ]; then
  echo "simulated postinstall failure" >&2
  exit 1
fi
if [ "${HOST102_NATIVE_BUILD_MS:-0}" != "0" ]; then
  python3 -c "import time; time.sleep(${HOST102_NATIVE_BUILD_MS} / 1000.0)"
fi
abi="${HOST102_SIMULATED_ABI:-$(node -p 'process.versions.modules' 2>/dev/null || echo unknown)}"
printf '{"abi":"%s","version":"2.0.0"}\\n' "$abi" > build/abi.json
"""


def patch_text(package, version, suffix=""):
    return (
        "--- a/index.js\n"
        "+++ b/index.js\n"
        "@@ -1 +1 @@\n"
        "-module.exports = '%s@%s';\n"
        "+module.exports = '%s@%s-patched%s';\n"
    ) % (package, version, package, version, suffix)


def lockfile(local_version, native_integrity, local_integrity, patch_hash, shared_integrity):
    """pnpm-lock.yaml v9.0 for the fixture workspace; real pnpm 10.15.1 accepts it frozen."""
    local_key = "local-dep@file:vendor/local-dep-%s.tgz" % local_version
    patched_key = "%s(patch_hash=%s)" % (local_key, patch_hash)
    native_key = "native-addon@file:vendor/native-addon-2.0.0.tgz"
    shared_key = "shared-lib@file:vendor/shared-lib-1.0.0.tgz"
    local_spec_root = "file:./vendor/local-dep-%s.tgz" % local_version
    local_spec_sub = "file:../../vendor/local-dep-%s.tgz" % local_version
    return """lockfileVersion: '9.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

patchedDependencies:
  local-dep@%(lv)s:
    hash: %(ph)s
    path: patches/local-dep@%(lv)s.patch

importers:

  .:
    dependencies:
      local-dep:
        specifier: %(spec_root)s
        version: %(patched_key)s
      native-addon:
        specifier: file:./vendor/native-addon-2.0.0.tgz
        version: %(native_key)s
      shared-lib:
        specifier: file:./vendor/shared-lib-1.0.0.tgz
        version: %(shared_key)s

  apps/web:
    dependencies:
      '@host102/ui':
        specifier: workspace:*
        version: link:../../packages/ui
      local-dep:
        specifier: %(spec_sub)s
        version: %(patched_key)s
      shared-lib:
        specifier: file:../../vendor/shared-lib-1.0.0.tgz
        version: %(shared_key)s

  packages/ui:
    dependencies:
      local-dep:
        specifier: %(spec_sub)s
        version: %(patched_key)s
      shared-lib:
        specifier: file:../../vendor/shared-lib-1.0.0.tgz
        version: %(shared_key)s

packages:

  %(local_key)s:
    resolution: {integrity: %(li)s, tarball: file:vendor/local-dep-%(lv)s.tgz}
    version: %(lv)s

  %(native_key)s:
    resolution: {integrity: %(ni)s, tarball: file:vendor/native-addon-2.0.0.tgz}
    version: 2.0.0

  %(shared_key)s:
    resolution: {integrity: %(si)s, tarball: file:vendor/shared-lib-1.0.0.tgz}
    version: 1.0.0

snapshots:

  %(patched_key)s: {}

  %(native_key)s: {}

  %(shared_key)s: {}
""" % {
        "lv": local_version,
        "ph": patch_hash,
        "spec_root": local_spec_root,
        "spec_sub": local_spec_sub,
        "patched_key": patched_key,
        "native_key": native_key,
        "local_key": local_key,
        "shared_key": shared_key,
        "li": local_integrity,
        "ni": native_integrity,
        "si": shared_integrity,
    }


def web_files(local_version, native_integrity):
    """Files of one frontend/web revision."""
    files = {}
    files["vendor/local-dep-%s.tgz" % local_version] = None  # filled by caller
    files["vendor/native-addon-2.0.0.tgz"] = None
    files["vendor/shared-lib-1.0.0.tgz"] = None
    patch = patch_text("local-dep", local_version)
    files["patches/local-dep@%s.patch" % local_version] = patch
    patch_hash = hashlib.sha256(patch.encode("utf-8")).hexdigest()
    manifest = {
        "name": "frontend-root",
        "version": "1.0.0",
        "private": True,
        "packageManager": "pnpm@10.15.1",
        "pnpm": {
            "onlyBuiltDependencies": ["native-addon"],
            "patchedDependencies": {"local-dep@%s" % local_version: "patches/local-dep@%s.patch" % local_version},
        },
        "dependencies": {
            "local-dep": "file:./vendor/local-dep-%s.tgz" % local_version,
            "native-addon": "file:./vendor/native-addon-2.0.0.tgz",
            "shared-lib": "file:./vendor/shared-lib-1.0.0.tgz",
        },
    }
    files["package.json"] = json.dumps(manifest, indent=2) + "\n"
    files[".gitignore"] = "node_modules/\n"
    files["pnpm-workspace.yaml"] = "packages:\n  - packages/*\n  - apps/*\n"
    files["packages/ui/package.json"] = json.dumps({
        "name": "@host102/ui", "version": "0.1.0", "main": "index.js",
        "dependencies": {
            "local-dep": "file:../../vendor/local-dep-%s.tgz" % local_version,
            "shared-lib": "file:../../vendor/shared-lib-1.0.0.tgz",
        },
    }, indent=2) + "\n"
    files["packages/ui/index.js"] = "module.exports = 'ui-%s';\n" % local_version
    files["apps/web/package.json"] = json.dumps({
        "name": "web", "version": "0.1.0", "private": True,
        "dependencies": {
            "@host102/ui": "workspace:*",
            "local-dep": "file:../../vendor/local-dep-%s.tgz" % local_version,
            "shared-lib": "file:../../vendor/shared-lib-1.0.0.tgz",
        },
    }, indent=2) + "\n"
    files["apps/web/index.js"] = "module.exports = require('@host102/ui') + '+web-%s';\n" % local_version
    return files, patch_hash


def build_web_revision(workdir, local_version, native_integrity, shared_repeat=256):
    files, patch_hash = web_files(local_version, native_integrity)
    local_tgz = workdir / ("vendor/local-dep-%s.tgz" % local_version)
    native_tgz = workdir / "vendor/native-addon-2.0.0.tgz"
    shared_tgz = workdir / "vendor/shared-lib-1.0.0.tgz"
    files.pop("vendor/local-dep-%s.tgz" % local_version)
    files.pop("vendor/native-addon-2.0.0.tgz")
    files.pop("vendor/shared-lib-1.0.0.tgz")
    local_files = package_files("local-dep", local_version, files={"data.txt": "original\n"})
    local_integrity = make_tarball(local_tgz, local_files)
    native_files = package_files(
        "native-addon", "2.0.0",
        extra={"scripts": {"postinstall": "sh build.sh"}},
        files={"build.sh": NATIVE_BUILD},
    )
    native_integrity = make_tarball(native_tgz, native_files)
    shared_files = package_files("shared-lib", "1.0.0", files={"big.txt": "shared-content\n" * shared_repeat})
    shared_integrity = make_tarball(shared_tgz, shared_files)
    files["vendor/local-dep-%s.tgz" % local_version] = local_tgz.read_bytes()
    files["vendor/native-addon-2.0.0.tgz"] = native_tgz.read_bytes()
    files["vendor/shared-lib-1.0.0.tgz"] = shared_tgz.read_bytes()
    files["pnpm-lock.yaml"] = lockfile(local_version, native_integrity, local_integrity,
                                       patch_hash, shared_integrity)
    return files, local_integrity, native_integrity


def init_repo(path, branch="main"):
    path = Path(path)
    path.mkdir(parents=True, exist_ok=True)
    git(path, "init", "-q", "-b", branch)
    return path


def commit_all(repo, message):
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", message)
    return git(repo, "rev-parse", "HEAD").stdout.strip()


def write_files(root, files):
    root = Path(root)
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            path.write_bytes(content)
        else:
            path.write_text(content, encoding="utf-8")


def build(root, shared_payload_bytes=None):
    """Builds the complete fixture under `root`; returns a JSON-serialisable description."""
    root = Path(root).resolve()
    root.mkdir(parents=True, exist_ok=True)
    (root / "home").mkdir(exist_ok=True)
    remotes = root / "remotes"
    remotes.mkdir(exist_ok=True)
    env = dict(GIT_ENV)

    # 1. The frontend/web source repository: two revisions.
    shared_repeat = 256 if shared_payload_bytes is None else max(1, shared_payload_bytes // len("shared-content\n"))
    native_probe = root / "probe-native.tgz"
    native_integrity = make_tarball(native_probe, package_files(
        "native-addon", "2.0.0",
        extra={"scripts": {"postinstall": "sh build.sh"}},
        files={"build.sh": NATIVE_BUILD},
    ))
    native_probe.unlink()
    web_src = init_repo(root / "web-src")
    heads = {}
    for label, version in (("v1", "1.0.0"), ("v2", "2.0.0")):
        if label == "v2":
            for old in (web_src / "vendor").glob("local-dep-1.0.0.tgz"):
                old.unlink()
            shutil.rmtree(web_src / "patches", ignore_errors=True)
        files, _, _ = build_web_revision(web_src, version, native_integrity, shared_repeat)
        write_files(web_src, files)
        commit = commit_all(web_src, "web %s: local-dep@%s" % (label, version))
        git(web_src, "tag", label)
        heads[label] = commit
    web_remote = remotes / "web.git"
    git(root, "init", "-q", "--bare", "-b", "main", str(web_remote))
    git(web_src, "remote", "add", "origin", "file://" + str(web_remote))
    git(web_src, "push", "-q", "origin", "main")
    git(web_src, "push", "-q", "origin", "--tags")

    # 2. The second submodule: must stay uninitialized unless selected.
    admin_src = init_repo(root / "admin-src")
    admin_heads = {}
    for label, version in (("v1", "1.0.0"), ("v2", "2.0.0")):
        (admin_src / "admin.txt").write_text("admin %s\n" % version, encoding="utf-8")
        commit = commit_all(admin_src, "admin %s" % label)
        git(admin_src, "tag", label)
        admin_heads[label] = commit
    admin_remote = remotes / "admin.git"
    git(root, "init", "-q", "--bare", "-b", "main", str(admin_remote))
    git(admin_src, "remote", "add", "origin", "file://" + str(admin_remote))
    git(admin_src, "push", "-q", "origin", "main")
    git(admin_src, "push", "-q", "origin", "--tags")

    # 3. The superproject: rev A pins v1, rev B pins v2, plus a backend script that needs no
    #    frontend bootstrap at all.
    super_repo = init_repo(root / "super")
    write_files(super_repo, {
        "backend/check.sh": "#!/bin/sh\nset -eu\ntest ! -e frontend/web/node_modules\ntest ! -e frontend/web/package.json\ntest ! -e frontend/admin/package.json\necho backend-ok\n",
        "README.md": "# host-102 fixture superproject\n",
    })
    commit_all(super_repo, "backend only")
    git(super_repo, "submodule", "add", "-q", "file://" + str(web_remote), "frontend/web")
    git(super_repo, "submodule", "add", "-q", "file://" + str(admin_remote), "frontend/admin")
    git(super_repo / "frontend/web", "checkout", "-q", "v1")
    git(super_repo / "frontend/admin", "checkout", "-q", "v1")
    rev_a = commit_all(super_repo, "rev A: web@v1 admin@v1")
    git(super_repo / "frontend/web", "checkout", "-q", "v2")
    git(super_repo / "frontend/admin", "checkout", "-q", "v2")
    rev_b = commit_all(super_repo, "rev B: web@v2 admin@v2")

    return {
        "root": str(root),
        "home": str(root / "home"),
        "super": str(super_repo),
        "remotes": {"web": str(web_remote), "admin": str(admin_remote)},
        "rev_a": rev_a,
        "rev_b": rev_b,
        "web": {"v1": heads["v1"], "v2": heads["v2"]},
        "admin": {"v1": admin_heads["v1"], "v2": admin_heads["v2"]},
    }


def checkout(desc, dest, revision="a", mode="clone"):
    """A fresh checkout of the superproject at rev A or rev B, submodules not initialized."""
    dest = Path(dest)
    if dest.exists():
        shutil.rmtree(dest)
    rev = desc["rev_a"] if revision == "a" else desc["rev_b"]
    env = dict(GIT_ENV)
    env["HOME"] = desc["home"]
    if mode == "worktree":
        dest.parent.mkdir(parents=True, exist_ok=True)
        git(desc["super"], "worktree", "add", "-q", "--detach", str(dest), rev, env=env)
    else:
        proc = subprocess.run(
            ["git", "-c", "protocol.file.allow=always", "clone", "-q", "file://" + desc["super"], str(dest)],
            env={**os.environ, **env}, capture_output=True, text=True,
        )
        if proc.returncode != 0:
            raise RuntimeError("clone failed: %s" % proc.stderr.strip())
        git(dest, "checkout", "-q", rev, env=env)
    return dest


def setup_worktree_super(desc, dest):
    """A clone of the superproject whose own HEAD can be used for `git worktree add`."""
    return checkout(desc, dest, "a", "clone")
