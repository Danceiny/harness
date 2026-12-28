"""Writer death and explicit discard on disposable LayerFS workspaces."""
import os
import secrets
import selectors
import signal
import subprocess
import sys
import time


_WRITER = """
import os, sys, time
with open(sys.argv[1], 'ab') as stream:
    stream.write(b'~tail')
    stream.flush()
    os.fsync(stream.fileno())
    os.write(1, b'Y')
    time.sleep(60)
"""


def kill_writer(path):
    with subprocess.Popen([sys.executable, '-I', '-c', _WRITER, str(path)],
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          stdin=subprocess.DEVNULL) as child:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(child.stdout, selectors.EVENT_READ)
                if not selector.select(15) or child.stdout.read(1) != b'Y':
                    raise RuntimeError('writer did not confirm durable tail')
        finally:
            child.kill()
        if child.wait(timeout=10) != -signal.SIGKILL:
            raise RuntimeError('writer exited before kill')


def recover(paths, commit, discard, mount):
    if len(paths) < 2 or len({p.resolve() for p in paths}) != len(paths):
        raise ValueError('need distinct sibling workspaces')
    name = '.recovery-' + secrets.token_hex(12)
    files = [p / name for p in paths]
    markers = [secrets.token_bytes(32) for _ in paths]
    for path, marker in zip(files, markers):
        with path.open('xb') as stream:
            stream.write(marker)

    def check_siblings():
        for path, marker in zip(files[1:], markers[1:]):
            if path.read_bytes() != marker:
                raise RuntimeError('sibling marker changed')

    commit(0)
    check_siblings()
    kill_writer(files[0])
    if files[0].read_bytes() != markers[0] + b'~tail':
        raise RuntimeError('tail missing after writer death')
    check_siblings()
    start = time.monotonic()
    discard(0)
    check_siblings()
    mount(0)
    elapsed = time.monotonic() - start
    if files[0].read_bytes() != markers[0]:
        raise RuntimeError('checkpoint mismatch after explicit discard')
    check_siblings()
    return dict(writer_signal='SIGKILL', tail_visible_after_kill=True,
                checkpoint_restored=True, tail_discarded=True,
                siblings_checked=len(paths)-1, siblings_isolated=True,
                discard_remount_s=elapsed)
