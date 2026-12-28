"""One independent agent per index. Replay on already prepared scratch roots."""
import argparse
import json
import os
from pathlib import Path
import time

from bench import digest, run


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('git', type=Path)
    parser.add_argument('layer', type=Path)
    parser.add_argument('index', type=int, choices=[0, 1])
    parser.add_argument('--external', action='store_true',
                        help='use preinstalled, private deps0 and deps1 under layer root')
    args = parser.parse_args()
    root = args.layer.resolve()
    state = root/'replay'
    state.mkdir(exist_ok=True)
    i = args.index
    name = 'r'+str(i)
    path = root/name
    path.mkdir()
    os.environ.update(LAYERFS_ROOT=str(root/'lr'), LAYERFS_CALLER='demo',
                      HARNESS_HOME=str(root/'har'))
    expected = digest(Path('src/dist'))

    def wait(key):
        deadline = time.monotonic()+600
        while not (state/key).exists():
            if time.monotonic() >= deadline:
                raise TimeoutError(key)
            time.sleep(.1)

    def signal(key):
        (state/(key+str(i))).touch(exist_ok=False)

    def barrier(key):
        signal(key)
        wait(key+str(1-i))

    def lf(*args):
        run('layerfs', *args)

    if i:
        wait('mounted0')
    lf('branch', 'fork', 's/h', name)
    lf('workspace', 'mount', 's/h', name, '--host', '--path', path, '--name', name)
    try:
        if not os.path.ismount(path):
            raise RuntimeError('mount missing')
        if args.external:
            deps = root/('deps'+str(i))
            if not (deps/'.bin/vite').is_file():
                raise RuntimeError('private dependencies missing')
            (path/'frontend/node_modules').symlink_to(deps, target_is_directory=True)
        barrier('mounted')
        for arm, workspace in [('git', args.git/('git'+str(i))), ('layer', path)]:
            folder = workspace/'frontend'
            probe = folder/'public'/'agent-probe.txt'
            with probe.open('x') as out:
                out.write(name)
            try:
                barrier(arm)
                start = time.monotonic()
                run('npm', 'run', 'build', cwd=folder)
                end = time.monotonic()
                output = folder/'dist/agent-probe.txt'
                if output.read_text() != name:
                    raise RuntimeError('output contamination')
                output.unlink()
                if digest(folder/'dist') != expected:
                    raise RuntimeError('output mismatch')
                row = dict(backend=arm, agent=i, start=start, end=end, equivalent=True)
                (state/(arm+str(i)+'.json')).write_text(json.dumps(row))
                print(json.dumps(row), flush=True)
            finally:
                probe.unlink()
            barrier(arm+'done')
    finally:
        lf('workspace', 'unmount', 'host:'+name, '--discard')


if __name__ == '__main__':
    main()
