"""Opt-in #537 experiment for trusted, sanitized Git worktrees. Never a gate."""
import argparse
from contextlib import nullcontext
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time
import uuid

from prepare import INSTALL, _runtime

# Production bundles still need the build tools declared as devDependencies.
BUILD_INSTALL = (*INSTALL, '--include=dev')


def fingerprint(tree, *, source=False):
    """Include ignored files, executable bits, empty dirs and raw file names."""
    h = hashlib.sha256()
    if not tree.is_dir() or tree.is_symlink():
        raise ValueError('expected a regular directory')
    for path in sorted(tree.rglob('*')):
        if source and path.name == '.git':
            continue
        if source and (path.name == '.npmrc' or path.name.startswith('.env')):
            raise ValueError('use a sanitized source')
        mode = path.lstat().st_mode
        if stat.S_ISREG(mode):
            content = hashlib.sha256(path.read_bytes()).hexdigest()
        elif stat.S_ISDIR(mode):
            content = None
        else:
            raise ValueError('only regular files and directories are supported')
        h.update(json.dumps([str(path.relative_to(tree)), mode, content]).encode())
    return h.hexdigest()


def revision(workspace):
    def git(repo, *args):
        return subprocess.check_output(['git', '-C', repo, *args], text=True,
                                       stderr=subprocess.DEVNULL).strip()

    module = workspace / 'frontend'
    try:
        for repo in (workspace, module):
            if Path(git(repo, 'rev-parse', '--show-toplevel')).resolve() != repo:
                return None
            if git(repo, 'status', '--porcelain', '--ignored', '--untracked-files=all',
                   '--ignore-submodules=none'):
                return None
        pin = git(workspace, 'rev-parse', 'HEAD:frontend')
        if not git(workspace, 'ls-tree', 'HEAD', '--', 'frontend').startswith('160000 '):
            return None
        if git(module, 'rev-parse', 'HEAD') != pin:
            return None
        if any(row.startswith('160000 ') for row in git(module, 'ls-files', '-s', '-z').split('\0')):
            return None
        return [git(workspace, 'rev-parse', 'HEAD'), pin]
    except (OSError, ValueError, subprocess.CalledProcessError):
        return None


def identity(workspace, domain, env, expected):
    pins = revision(workspace)
    if not pins or not domain or not env['NODE_ENV'] or not expected:
        return None
    try:
        tools = list(_runtime())
        for name in ('node', 'npm'):
            binary = Path(shutil.which(name, path=env['PATH']) or '')
            tools.append(hashlib.sha256(binary.read_bytes()).hexdigest())
        data = ['frontend-v1', domain, pins, fingerprint(workspace / 'frontend', source=True),
                BUILD_INSTALL, 'npm run build', tools, env, expected]
        return hashlib.sha256(json.dumps(data, sort_keys=True).encode()).hexdigest()
    except (OSError, ValueError, subprocess.CalledProcessError):
        return None


def build(source, output, packages, env):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        # Only the reviewed frontend module is visible to the build.
        tree = home / 'src'
        shutil.copytree(source, tree, ignore=shutil.ignore_patterns('.git'), symlinks=True)
        fingerprint(tree, source=True)
        if (tree / 'dist').exists() or (tree / 'node_modules').exists():
            raise ValueError('use a source checkout without generated outputs')
        settings = dict(env, HOME=tmp, npm_config_cache=str(packages),
                        npm_config_update_notifier='false', npm_config_offline='true')
        for command in (BUILD_INSTALL, ('npm', 'run', 'build')):
            subprocess.run(command, cwd=tree, env=settings, check=True, timeout=300,
                           stdout=subprocess.DEVNULL)
        dist = tree / 'dist'
        if dist.is_symlink() or not dist.is_dir() or not any(p.is_file() for p in dist.rglob('*')):
            raise ValueError('missing build output')
        fingerprint(dist)
        shutil.copytree(dist, output)


def run(workspace, state, output, task, *, domain='', expected='', deterministic=False,
        online=False, clear=False):
    start = time.monotonic()
    if Path(output).is_symlink() or Path(state).is_symlink():
        raise ValueError('use private paths without symlinks')
    workspace, state, output = (Path(p).resolve() for p in (workspace, state, output))
    if any(a == b or a in b.parents for a, b in (
            (workspace, state), (state, workspace), (workspace, output),
            (output, workspace), (state, output), (output, state))):
        raise ValueError('workspace, private state and output must be separate')
    for destination in (state, output):
        for directory in (destination, *destination.parents):
            if directory.name == '.git' or os.path.lexists(directory / '.git'):
                raise ValueError('keep state and output outside all Git worktrees')
    if output.exists() or not task.strip():
        raise ValueError('supply a task and a fresh output path')
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    if state.stat().st_mode & 0o077:
        raise ValueError('private state must not grant group or other access')
    env = {'PATH': os.environ['PATH'], 'NODE_ENV': os.environ.get('NODE_ENV', 'production'),
           'LANG': 'C', 'TZ': 'UTC'}
    source = workspace / 'frontend'
    if source.is_symlink() or not source.is_dir():
        raise ValueError('missing frontend module')
    reason = 'online' if online else 'not-declared'
    key = None
    if deterministic and not online:
        key = identity(workspace, domain, env, expected)
        reason = 'cold' if key else 'unknown-or-dirty'
    if clear and not key:
        raise ValueError('cannot evict an unidentified entry')

    run_id = uuid.uuid4().hex
    # Receipts outlive eviction. Only producers for the same key serialize.
    with ((state / (key + '.lock')).open('a') if key else nullcontext()) as lock:
        if key:
            fcntl.flock(lock, fcntl.LOCK_EX)

        entry = state / (key or run_id)
        if clear and entry.exists():
            shutil.rmtree(entry)
            reason = 'evicted'
        origin = None
        if key and entry.exists():
            try:
                original = (entry / 'origin').read_text()
                if uuid.UUID(original).hex != original:
                    raise ValueError('invalid receipt id')
                receipt = json.loads((state / (original + '.json')).read_text())
                if (isinstance(receipt, dict) and receipt.get('id') == original
                        and receipt.get('origin') == original and receipt.get('key') == key
                        and receipt.get('digest') == expected == fingerprint(entry / 'dist')):
                    origin = original
            except (ValueError, OSError):
                pass
            if not origin:
                shutil.rmtree(entry)
                reason = 'invalid-entry'
        if origin:
            shutil.copytree(entry / 'dist', output)
            reason = 'equivalent-inputs'
        else:
            build(source, output, state / 'npm', env)
        digest = fingerprint(output)
        if expected and digest != expected:
            raise RuntimeError('output differs from the independent reference')
        if key and identity(workspace, domain, env, expected) != key:
            raise RuntimeError('inputs changed during execution')
        result = dict(id=run_id, task=task, origin=origin or run_id, hit=bool(origin),
                      reason=reason, key=key, digest=digest, seconds=time.monotonic()-start)
        with (state / (run_id + '.json')).open('x') as receipt:
            json.dump(result, receipt)
        if key and not origin:
            with tempfile.TemporaryDirectory(dir=state) as tmp:
                stage = Path(tmp) / 'entry'
                shutil.copytree(output, stage / 'dist')
                (stage / 'origin').write_text(run_id)
                stage.rename(entry)
        return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('workspace', 'state', 'output', 'task'):
        parser.add_argument(name)
    for name in ('domain', 'expected'):
        parser.add_argument('--' + name, default='')
    for name in ('deterministic', 'online', 'clear'):
        parser.add_argument('--' + name, action='store_true')
    print(json.dumps(run(**vars(parser.parse_args()))))
