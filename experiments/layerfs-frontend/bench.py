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
import time

clock = time.monotonic


def run(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, timeout=300, text=True).strip()


def parallel(n, fn):
    with concurrent.futures.ThreadPoolExecutor(n) as pool:
        return list(pool.map(fn, range(n)))


def digest(path):
    h = hashlib.sha256()
    files = sorted(p for p in path.rglob('*') if p.is_file())
    if not files:
        raise ValueError('empty build')
    for p in files:
        h.update(str(p.relative_to(path)).encode() + b'\0')
        h.update(hashlib.sha256(p.read_bytes()).digest())
    return h.digest()


def install(path):
    run('npm', 'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund', cwd=path)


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
    git(base, 'submodule', 'add', '-q', export, 'frontend')
    git(base, 'commit', '-qm', 'pin')
    return base


def cpu():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def batch(root, base, n, backend, expected):
    layer = backend != 'git'
    paths = [root/(backend+str(i)) for i in range(n)]
    live = set()
    start, initial = clock(), cpu()

    def lf(*args):
        return run('layerfs', *args)

    def produce():
        seed = root/'seed'
        git(root, 'clone', '-q', '--recurse-submodules', '--no-local', base, seed)
        if backend == 'layer':
            install(seed/'frontend')
        lf('home', 'init')
        lf('store', 'create', 's')
        lf('project', 'init', 's/h', seed)

    def mount(i):
        paths[i].mkdir(exist_ok=True)
        name = 'f'+str(i)
        lf('workspace', 'mount', 's/h', name, '--host', '--path', paths[i], '--name', name)
        live.add(i)
        if not os.path.ismount(paths[i]):
            raise RuntimeError('mount not confirmed')

    def discard(i):
        lf('workspace', 'unmount', 'host:f'+str(i), '--discard')
        live.remove(i)

    def commit(i):
        lf('workspace', 'commit', 'host:f'+str(i), '-m', 'checkpoint')

    def checkout(i):
        git(base, 'worktree', 'add', '-q', '--detach', paths[i], 'HEAD')
        git(paths[i], 'submodule', 'update', '-q', '--init', 'frontend')
        install(paths[i]/'frontend')

    def build(i):
        folder = paths[i]/'frontend'
        (folder/'node_modules/.probe').write_text(str(i))
        t = clock()
        run('npm', 'run', 'build', cwd=folder)
        return clock()-t

    try:
        if layer:
            from prepare import ensure
            from recovery import recover
            if backend == 'layer':
                parallel(n, lambda _: ensure(root, root/'export', produce))
            else:
                produce()
            for i in range(n):
                lf('branch', 'fork', 's/h', 'f'+str(i))
                mount(i)
            if backend == 'source':
                parallel(n, lambda i: install(paths[i]/'frontend'))
        else:
            parallel(n, checkout)
        ready = clock()
        print(backend, 'ready', flush=True)
        times = parallel(n, build)
        end = clock()
        cost = cpu()-initial
        for i, path in enumerate(paths):
            if (path/'frontend/node_modules/.probe').read_text() != str(i):
                raise RuntimeError('dependency writes leaked')
            if digest(path/'frontend/dist') != expected:
                raise RuntimeError('output mismatch')
        result = dict(backend=backend, workers=n, prep_s=ready-start,
                      build_s=end-ready, worker_s=times, child_cpu_s=cost,
                      builds_min=n*60/(end-start), equivalent=True)
        print(json.dumps(result), flush=True)
        (root/(backend+'.json')).write_text(json.dumps(result))
        if layer:
            if (root/'seed/frontend/node_modules/.probe').exists():
                raise RuntimeError('seed changed')
            result['recovery'] = recover(paths, commit, discard, mount)
            (root/(backend+'.json')).write_text(json.dumps(result))
    finally:
        for i in sorted(live):
            discard(i)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('source', type=Path)
    parser.add_argument('root', type=Path)
    parser.add_argument('--workers', type=int, default=2)
    parser.add_argument('--backend', choices=['git', 'layer', 'source', 'both'], default='both')
    args = parser.parse_args()
    if args.workers < 2:
        parser.error('need siblings')
    root = args.root.resolve()
    root.mkdir(mode=0o700)
    os.environ.update(LAYERFS_ROOT=str(root/'lr'), LAYERFS_CALLER='demo',
                      HARNESS_HOME=str(root/'har'), GIT_CONFIG_GLOBAL='/dev/null',
                      GIT_CONFIG_SYSTEM='/dev/null', GIT_AUTHOR_NAME='bench',
                      GIT_AUTHOR_EMAIL='bench@example.invalid', GIT_COMMITTER_NAME='bench',
                      GIT_COMMITTER_EMAIL='bench@example.invalid')
    print(platform.system(), run('node', '-v'), run('npm', '-v'), flush=True)
    expected = digest(args.source/'dist')
    base = setup(root, args.source)
    for backend in (('git', 'layer') if args.backend == 'both' else (args.backend,)):
        if args.backend in ('both', backend):
            batch(root, base, args.workers, backend, expected)


if __name__ == '__main__':
    main()
