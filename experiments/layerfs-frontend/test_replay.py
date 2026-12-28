import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from replay_report import report


class ReplayTest(TestCase):
    def test_only_overlapping_valid_pairs(self):
        with TemporaryDirectory() as temp:
            state = Path(temp)
            for arm in ('git', 'layer'):
                for i in range(2):
                    path = state/(arm+str(i)+'.json')
                    row = dict(backend=arm, agent=i, equivalent=True, start=100+i,
                               end=104+i, extra='private')
                    path.write_text(json.dumps(row))
            self.assertEqual(report(state)[1]['end_s'], 5)
            self.assertNotIn('private', str(report(state)))
            for change in [dict(start=104), dict(equivalent=False), dict(end=float('nan'))]:
                path.write_text(json.dumps({**row, **change}))
                with self.assertRaises(ValueError):
                    report(state)
