"""Validate paired agent runs and emit only relative timings."""
import json
import math
from pathlib import Path
import sys


def report(state):
    rows = []
    for arm in ('git', 'layer'):
        pair = []
        for i in range(2):
            row = json.loads((state/(arm+str(i)+'.json')).read_text())
            if (row['backend'] != arm or row['agent'] != i or row['equivalent'] is not True
                    or not all(math.isfinite(row[k]) for k in ('start', 'end'))):
                raise ValueError('invalid agent result')
            pair.append(row)
        origin = min(r['start'] for r in pair)
        if max(r['start'] for r in pair) >= min(r['end'] for r in pair):
            raise ValueError('no concurrent builds')
        for i, r in enumerate(pair):
            rows.append(dict(backend=arm, agent=i, start_s=r['start']-origin,
                             end_s=r['end']-origin, equivalent=True))
    return rows


if __name__ == '__main__':
    print(json.dumps(report(Path(sys.argv[1])/'replay'), indent=2))
