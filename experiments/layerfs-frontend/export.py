"""Export allowlisted files at a parent gitlink without copying Git metadata."""
import argparse
from pathlib import Path
import subprocess


def export(parent, module, output, paths):
    def git(repo, *args):
        return subprocess.check_output(['git', '-C', repo, *args])

    revision = git(parent, 'rev-parse', 'HEAD').strip().decode()
    entry = git(parent, 'ls-tree', '-z', revision, '--', module).rstrip(b'\0')
    meta, _, name = entry.partition(b'\t')
    if name != module.encode() or not meta.startswith(b'160000 commit '):
        raise ValueError('not an exact gitlink')
    pin = meta.split()[2].decode()
    source = parent/module
    if git(source, 'rev-parse', 'HEAD').strip().decode() != pin:
        raise ValueError('submodule checkout differs from gitlink')
    entries = git(source, '--literal-pathspecs', 'ls-tree', '-rz', pin, '--', *paths)
    output.mkdir(mode=0o700)
    for row in entries.split(b'\0'):
        if not row:
            continue
        meta, name = row.split(b'\t', 1)
        mode, kind, oid = meta.split()
        path = Path(name.decode())
        if (kind != b'blob' or mode not in (b'100644', b'100755')
                or path.is_absolute() or any(part in {'.git', '..', '.npmrc'}
                or part.startswith('.env') for part in path.parts)):
            raise ValueError('unsafe export entry')
        target = output/path
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open('xb') as f:
            f.write(git(source, 'cat-file', 'blob', oid.decode()))
        target.chmod(int(mode, 8) & 0o777)
    for name in ('package.json', 'package-lock.json'):
        if not (output/name).is_file():
            raise ValueError('missing package inputs')


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('parent', type=Path)
    p.add_argument('module')
    p.add_argument('output', type=Path)
    p.add_argument('paths', nargs='+')
    export(**vars(p.parse_args()))
