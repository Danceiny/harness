"""Compare identical CLI work in isolated homes. No uploads, no real data."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import time

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--candidate', default='target/debug/harness')
    parser.add_argument('--baseline')
    parser.add_argument('--pairs', type=int, default=30)
    args = parser.parse_args()
    if args.pairs < 20:
        parser.error('need >=20 pairs')
    with tempfile.TemporaryDirectory() as directory:
        base = Path(directory)
        modes = {'off': args.candidate, 'local': args.candidate}
        if args.baseline:
            modes['baseline'] = args.baseline

        def call(mode, *words):
            home = base / mode
            home.mkdir(exist_ok=True)
            env = dict(HOME=str(home), HARNESS_HOME=str(home/'machine'),
                       PATH='/usr/bin:/bin', CI='1')
            start = time.monotonic_ns()
            output = subprocess.check_output([Path(modes[mode]).resolve(), *words],
                                             cwd=home, env=env, timeout=15)
            return (time.monotonic_ns()-start)/1000000, output

        call('local', 'telemetry', 'local')
        samples = {m: [] for m in modes}
        for i in range(args.pairs + 1):
            for mode in (list(modes) if i%2 else list(reversed(modes))):
                duration, output = call(mode, 'version')
                assert output.startswith(b'harness ')
                if i:
                    samples[mode].append(duration)
        status = json.loads(call('local','telemetry','preview')[1])
        assert not status['sending'] and not status['queued']
        assert status['local']['version/attempts'] == args.pairs+1
        assert not (base/'off'/'machine'/'telemetry').exists()
        print(json.dumps({m: {'n': len(times), 'p50_ms': sorted(times)[math.ceil(.5*len(times))-1],
                              'p95_ms': sorted(times)[math.ceil(.95*len(times))-1]}
                          for m,times in samples.items()},indent=2))

if __name__ == '__main__':
    main()
