"""Offline comparison for concurrent scripted build agents. Requires Python 3.9+, Git and Node 18+."""
import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

BUILD = r"""
const {Worker, isMainThread, workerData} = require('node:worker_threads');
const fs = require('node:fs');
const now = () => Number(process.hrtime.bigint() / 1000n);
function compress({id, n, pkg}) {
    const {gzipSync} = require('node:zlib');
    for (let i = id; i < 16; i += n) {
        const file = 'chunk-' + i + '.js';
        fs.writeFileSync('dist/' + pkg + '-' + file + '.gz', gzipSync(fs.readFileSync(file)));
    }
}
if (isMainThread) {
    const entered = Date.now();
    const start = now();
    const n = Number(process.env.HARNESS_RESOURCE_JOBS || 8);
    (async () => {
        for (let pkg = 0; pkg < Number(process.env.PACKAGES); pkg++) {
            if (n === 1) {
                compress({id:0, n, pkg});
                continue;
            }
            const workers = Array.from({length:n}, (_, id) => new Promise((resolve, reject) => {
                const worker = new Worker(__filename, {workerData:{id,n,pkg}});
                worker.on('error', reject);
                worker.on('exit', code => code ? reject(Error(String(code))) : resolve());
            }));
            await Promise.all(workers);
        }
        fs.writeFileSync('timing.json', JSON.stringify([start, now(), n, process.resourceUsage().maxRSS, process.cpuUsage(), entered,
            Number(process.env.HARNESS_RESOURCE_ADMISSION_MS || 0),
            Number(process.env.HARNESS_RESOURCE_ACTIVE_LIMIT || 0)]));
    })();
} else {
    compress(workerData);
}
"""


def setup(root, count, env):
    def git(directory, *args):
        subprocess.run(['git', '-c', 'protocol.file.allow=always', *args],
                       cwd=directory, env=env, check=True, stdout=subprocess.DEVNULL)

    source, repo = root / 'frontend', root / 'parent'
    for directory in (source, repo):
        directory.mkdir()
        git(directory, 'init', '-q')
    (source / 'build.js').write_text(BUILD)
    for i in range(16):
        (source / f'chunk-{i}.js').write_text(''.join(
            f'export const item{j} = "asset-{i}-{j*7919}";\n' for j in range(8000)))
    git(source, 'add', '.')
    git(source, 'commit', '-qm', 'fixture')
    git(repo, 'submodule', 'add', '-q', str(source), 'web')
    git(repo, 'commit', '-qm', 'pin frontend')
    agents = []
    for i in range(count):
        checkout = root / f'agent-{i}'
        git(repo, 'worktree', 'add', '-q', '--detach', str(checkout))
        git(checkout, 'submodule', 'update', '-q', '--init', '--', 'web')
        agents.append(checkout / 'web')
    return agents


def run(binary, agents, env, mode, slots, workers, baseline_workers):
    prefix = []
    child_env = env.copy()
    if mode == 'baseline':
        child_env["HARNESS_RESOURCE_JOBS"] = str(baseline_workers)
    elif mode == 'adaptive':
        prefix = [binary, 'resource', 'run', '--adaptive', '--']
    else:
        prefix = [binary, 'resource', 'run', '--']
        child_env.update(HARNESS_RESOURCE_SLOTS=str(slots), HARNESS_RESOURCE_JOBS=str(workers))
    for path in agents:
        (path / 'timing.json').unlink(missing_ok=True)
        (path / 'dist').mkdir(exist_ok=True)
        if env['INCREMENTAL'] == '0':
            for file in (path / 'dist').glob('*.gz'):
                file.unlink()
    start = time.monotonic()
    children, submitted = [], []
    for path in agents:
        # Cross-language wall time for launch-to-script delay only. Build overlap
        # and end-to-end elapsed time use monotonic clocks.
        submitted.append(time.time_ns() // 1_000_000)
        children.append(subprocess.Popen(prefix + ['node', 'build.js'], cwd=path,
                                         env=child_env, stdout=subprocess.DEVNULL))
    codes = [p.wait() for p in children]
    elapsed = time.monotonic() - start
    if any(codes):
        raise RuntimeError(codes)
    events, digests, rss = [], set(), []
    cpu_us = 0
    delays, budgets, waits, limits = [], [], [], []
    for path, sent in zip(agents, submitted):
        begin, end, jobs, peak_rss, cpu, entered, wait, limit = json.loads((path / 'timing.json').read_text())
        cpu_us += cpu["user"] + cpu["system"]
        rss.append(peak_rss)
        delays.append(entered - sent)
        budgets.append(jobs)
        waits.append(wait)
        limits.append(limit)
        expected = {'baseline': baseline_workers, 'fixed': workers}.get(mode)
        if not isinstance(jobs, int) or jobs < 1 or (expected is not None and jobs != expected):
            raise RuntimeError('unexpected worker budget')
        events.extend([(begin, 1), (end, -1)])
        digest = hashlib.sha256()
        for pkg in range(int(env['PACKAGES'])):
            for i in range(16):
                digest.update((path / 'dist' / f'{pkg}-chunk-{i}.js.gz').read_bytes())
        digests.add(digest.hexdigest())
    if len(digests) != 1:
        raise RuntimeError('agents produced different output')
    peak = active = 0
    for _, delta in sorted(events):
        active += delta
        peak = max(active, peak)
    if mode == 'fixed' and peak > slots:
        raise RuntimeError('slot limit exceeded')
    return dict(limited=mode != 'baseline', seconds=elapsed, peak_builds=peak,
                node_cpu_s=cpu_us/1e6, median_node_peak_kib=statistics.median(rss),
                workers_per_build=jobs if len(set(budgets)) == 1 else budgets,
                sha256=digests.pop(), launch_to_script_ms=delays, admission_ms=waits, slot_limits=limits)


def comparison(results, agents, env):
    summary = {}
    for mode, rows in results.items():
        elapsed = statistics.median(r['seconds'] for r in rows)
        delays = [d for row in rows for d in row['launch_to_script_ms']]
        summary[mode] = dict(
            median_s=elapsed, builds_per_s=agents/elapsed,
            throughput_ratio=summary.get('baseline', {}).get('median_s', elapsed)/elapsed,
            median_launch_to_script_ms=statistics.median(delays),
            median_admission_ms=statistics.median(d for row in rows for d in row['admission_ms']),
            median_node_cpu_s=statistics.median(r['node_cpu_s'] for r in rows),
            median_node_peak_kib=statistics.median(r['median_node_peak_kib'] for r in rows))
    info = dict(os=platform.system(), arch=platform.machine(), logical_cpus=os.cpu_count(),
                node=subprocess.check_output(['node', '--version'], env=env, text=True).strip())
    if hasattr(os, 'sched_getaffinity'):
        info['affinity_cpus'] = len(os.sched_getaffinity(0))
    return dict(system=info, modes=summary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('--agents', type=int, default=6)
    parser.add_argument('--rounds', type=int, default=4)
    parser.add_argument('--packages', type=int, default=1)
    parser.add_argument('--slots', type=int, default=2)
    parser.add_argument('--workers', type=int, default=2)
    parser.add_argument('--baseline-workers', type=int, default=8)
    parser.add_argument('--compare-adaptive', action='store_true',
                        help='compare direct, fixed and adaptive builds (use 3 or 6 rounds for position balance)')
    parser.add_argument('--incremental', action='store_true',
                        help='overwrite previous outputs without removing them before each build')
    args = parser.parse_args()
    if not all(1 <= n <= 64 for n in (args.slots, args.workers, args.baseline_workers)):
        parser.error("slot and worker counts must be 1..64")
    if args.packages < 1 or args.agents < 1 or args.rounds < 1:
        parser.error('positive counts required')
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        env = dict(INCREMENTAL=str(int(args.incremental)), PACKAGES=str(args.packages), PATH=os.environ['PATH'], HOME=str(root), HARNESS_HOME=str(root / 'state'),
                   GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='Fixture', GIT_COMMITTER_NAME='Fixture',
                   GIT_AUTHOR_EMAIL='test@example.invalid', GIT_COMMITTER_EMAIL='test@example.invalid')
        agents = setup(root, args.agents, env)
        modes = ('baseline', 'fixed', 'adaptive') if args.compare_adaptive else ('baseline', 'fixed')
        results = {mode: [] for mode in modes}
        hashes = set()
        for i in range(args.rounds):
            # Rotate through each position, then reverse for carryover balance.
            offset = i % len(modes)
            order = modes[offset:] + modes[:offset]
            if args.compare_adaptive and (i // len(modes)) % 2:
                order = order[::-1]
            for position, mode in enumerate(order, 1):
                row = run(binary, agents, env, mode, args.slots, args.workers, args.baseline_workers)
                if args.compare_adaptive:
                    row.update(mode=mode, round=i+1, position=position, load1=os.getloadavg()[0])
                else:
                    for key in ('launch_to_script_ms', 'admission_ms', 'slot_limits'):
                        del row[key]
                print(json.dumps(row), flush=True)
                results[mode].append(row)
                hashes.add(row['sha256'])
                if len(hashes) > 1:
                    raise RuntimeError('build output changed across runs')
        baseline, managed = (statistics.median(row['seconds'] for row in results[key])
                             for key in ('baseline', 'fixed'))
        report = dict(baseline_workers=args.baseline_workers, incremental=args.incremental,
                      slots=args.slots, workers=args.workers, packages=args.packages,
                      agents=args.agents, rounds=args.rounds, baseline_median_s=baseline,
                      managed_median_s=managed, throughput_ratio=baseline/managed)
        if args.compare_adaptive:
            report.update(comparison(results, args.agents, env), sha256=hashes.pop())
        print(json.dumps(report))


if __name__ == '__main__':
    main()
