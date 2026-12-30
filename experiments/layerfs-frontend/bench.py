"""Run only on a trusted, sanitized frontend export with a private warm npm cache."""
import argparse
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import subprocess
import tempfile
import time

from failure import ArtifactError, ImportFailure

clock = time.monotonic


def run(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, timeout=300, text=True).strip()


def parallel(n, fn):
    with concurrent.futures.ThreadPoolExecutor(n) as pool:
        return list(pool.map(fn, range(n)))


def digest(path):
    h = hashlib.sha256()
    if not path.exists():
        raise ArtifactError('artifact missing')
    files = sorted(p for p in path.rglob('*') if p.is_file())
    if not files:
        raise ArtifactError('empty build')
    for p in files:
        h.update(str(p.relative_to(path)).encode() + b'\0')
        h.update(hashlib.sha256(p.read_bytes()).digest())
    return h.digest()


def install(path):
    from prepare import INSTALL
    try:
        run(*INSTALL, cwd=path)
    except subprocess.TimeoutExpired as exc:
        raise ImportFailure(f'npm ci timed out: {exc}') from exc
    except subprocess.CalledProcessError as exc:
        raise ImportFailure(f'npm ci failed: {exc}') from exc


def git(path, *args):
    return run('git', '-c', 'protocol.file.allow=always', '-C', path, *args)


def setup(root, source):
    export, base = root/'export', root/'base'
    shutil.copytree(source, export, ignore=shutil.ignore_patterns(
        '.git', '.env*', '.npmrc', 'node_modules', 'dist'))
    (export/'.gitignore').write_text('node_modules/\ndist/\n')
    git(export, 'init', '-q')
    git(export, 'add', '-f', '.')
    git(export, 'commit', '-qm', 'export')
    base.mkdir()
    git(base, 'init', '-q')
    # Pin the gitlink without materializing the module in the parent.
    git(base, 'config', '-f', '.gitmodules', 'submodule.frontend.path', 'frontend')
    git(base, 'config', '-f', '.gitmodules', 'submodule.frontend.url', export)
    git(base, 'add', '.gitmodules')
    git(base, 'update-index', '--add', '--cacheinfo', '160000',
        git(export, 'rev-parse', 'HEAD'), 'frontend')
    git(base, 'commit', '-qm', 'pin')
    return base


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def prepare_project(root, produce):
    from prepare import ensure

    def attempt():
        # Under the producer lock, before any branch can be mounted. Keep
        # failed imports for diagnosis without reusing a half-written store.
        if (root / '.import-started').exists():
            failed = Path(tempfile.mkdtemp(prefix='failed-', dir=root))
            for name in ('seed', 'lr'):
                path = root / name
                if path.exists():
                    path.rename(failed / name)
        (root / '.import-started').touch()
        produce()

    return ensure(root, root / 'export', attempt)


def inspect_parent(root, base, n):
    # Source-only tasks need the parent's gitlink, not the frontend checkout.
    def checkout(i):
        path = root / f'inspect{i}'
        git(base, 'worktree', 'add', '-q', '--detach', path, 'HEAD')
        if not git(path, 'submodule', 'status', 'frontend').startswith('-'):
            raise ArtifactError('unexpected initialized frontend')

    start = clock()
    parallel(n, checkout)
    print(json.dumps(dict(backend='inspect', workers=n, prep_s=clock()-start)))


def batch(root, base, n, backend, expected, wave=0):
    layer = backend != 'git'
    prefix = f'w{wave}-' if wave else ''
    names = [prefix+'f'+str(i) for i in range(n)]
    paths = [root/(prefix+backend+str(i)) for i in range(n)]
    report = root / (prefix+backend+'.json')
    live = set()
    start, initial = clock(), cpu()

    def lf(*args):
        return run('layerfs', *args)

    def prepare_call(step, fn):
        try:
            return fn()
        except subprocess.TimeoutExpired as exc:
            raise ImportFailure(f'{step} timed out: {exc}') from exc
        except (subprocess.CalledProcessError, RuntimeError) as exc:
            raise ImportFailure(f'{step} failed: {exc}') from exc

    def produce():
        seed = root/'seed'

        def clone():
            git(root, 'clone', '-q', '--no-local', base, seed)
            git(seed, 'submodule', 'update', '-q', '--init', 'frontend')
            if backend == 'layer':
                install(seed/'frontend')
            lf('home', 'init')
            lf('store', 'create', 's')

        prepare_call('clone', clone)
        prepare_call('project init', lambda: lf('project', 'init', 's/h', seed))

    def mount(i):
        paths[i].mkdir(exist_ok=True)
        name = names[i]

        def do_mount():
            lf('workspace', 'mount', 's/h', name, '--host', '--path', paths[i], '--name', name)
            live.add(i)
            if not os.path.ismount(paths[i]):
                raise RuntimeError('mount not confirmed')

        prepare_call('mount', do_mount)

    def discard(i):
        lf('workspace', 'unmount', 'host:'+names[i], '--discard')
        live.remove(i)

    def commit(i):
        lf('workspace', 'commit', 'host:'+names[i], '-m', 'checkpoint')

    def checkout(i):
        def clone_worktree():
            git(base, 'worktree', 'add', '-q', '--detach', paths[i], 'HEAD')
            git(paths[i], 'submodule', 'update', '-q', '--init', 'frontend')
            install(paths[i]/'frontend')

        prepare_call('git-worktree', clone_worktree)

    def build(i):
        folder = paths[i]/'frontend'
        probe = folder/'node_modules/.probe'
        if probe.exists():
            raise ArtifactError('dependency writes leaked into a fresh branch')
        probe.write_text(prefix+str(i))
        t = clock()
        try:
            run('npm', 'run', 'build', cwd=folder)
        except subprocess.TimeoutExpired as exc:
            raise ArtifactError(f'build timed out: {exc}') from exc
        except subprocess.CalledProcessError as exc:
            raise ArtifactError(f'build failed: {exc}') from exc
        return clock()-t

    try:
        if layer:
            from recovery import recover
            if backend == 'layer':
                # All siblings share the same immutable export. Validate once per
                # wave, keeping the file lock for independent callers.
                prepare_call('prepare', lambda: prepare_project(root, produce))
            else:
                produce()
            for i in range(n):
                prepare_call('branch', lambda: lf('branch', 'fork', 's/h', names[i]))
                mount(i)
            if backend == 'source':
                prepare_call('install', lambda: parallel(n, lambda i: install(paths[i]/'frontend')))
        else:
            # Worktrees share .git/config. Register once before sibling
            # updates so concurrent --init calls cannot contend on its lock.
            if not wave:
                prepare_call('register', lambda: git(base, 'submodule', 'init', 'frontend'))
            parallel(n, checkout)
        ready = clock()
        print(backend, 'ready', flush=True)
        times = parallel(n, build)
        end = clock()
        cost = cpu()-initial
        for i, path in enumerate(paths):
            probe = path/'frontend/node_modules/.probe'
            if not probe.is_file() or probe.read_text() != prefix+str(i):
                raise ArtifactError('dependency writes leaked')
            if digest(path/'frontend/dist') != expected:
                raise ArtifactError('output mismatch')
        result = dict(backend=backend, workers=n, prep_s=ready-start,
                      build_s=end-ready, worker_s=times, child_cpu_s=cost,
                      builds_min=n*60/(end-start), equivalent=True)

        if layer:
            if (root/'seed/frontend/node_modules/.probe').exists():
                raise ArtifactError('seed changed')
            try:
                result['recovery'] = recover(paths, commit, discard, mount)
            except Exception as exc:
                raise ArtifactError(f'recovery failed: {exc}') from exc
        report.write_text(json.dumps(result))
        print(json.dumps(result), flush=True)
    finally:
        for i in sorted(live):
            discard(i)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('source', type=Path)
    parser.add_argument('root', type=Path)
    parser.add_argument('--workers', type=int, default=2)
    parser.add_argument('--backend', choices=['git', 'layer', 'source', 'both', 'inspect'], default='both')
    parser.add_argument('--waves', type=int, default=1)
    args = parser.parse_args()
    if args.waves < 1 or (args.waves > 1 and args.backend in ('inspect', 'source')):
        parser.error('multiple waves require git, layer or both')
    if args.workers < 2:
        parser.error('need siblings')
    root = args.root.resolve()
    root.mkdir(mode=0o700)
    os.environ.update(LAYERFS_ROOT=str(root/'lr'), LAYERFS_CALLER='demo',
                      HARNESS_HOME=str(root/'har'), GIT_CONFIG_GLOBAL='/dev/null',
                      GIT_CONFIG_SYSTEM='/dev/null', GIT_AUTHOR_NAME='bench',
                      GIT_AUTHOR_EMAIL='bench@example.invalid', GIT_COMMITTER_NAME='bench',
                      GIT_COMMITTER_EMAIL='bench@example.invalid')
    if args.backend == 'inspect':
        return inspect_parent(root, setup(root, args.source), args.workers)
    print(platform.system(), run('node', '-v'), run('npm', '-v'), flush=True)
    expected = digest(args.source/'dist')
    base = setup(root, args.source)
    for backend in (('git', 'layer') if args.backend == 'both' else (args.backend,)):
        for wave in range(args.waves):
            batch(root, base, args.workers, backend, expected, wave)


if __name__ == '__main__':
    main()
